//! A tunnel from start to stop: ask for it, connect once, pass each call to the local service, and end it.
use crate::control::{self, Created, Wanted};
use crate::forward;
use crate::local::{Local, Mode};
use crate::stop::Stop;
use crate::TunnelArgs;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub const PROTOCOL: &str = "aisense.tunnel.v1";
const INPUT_MAX: usize = 1_000_000;
const AT_ONCE: usize = 5;
// Base64 of the largest call or answer, and room for the fields around it.
const MESSAGE_MAX: usize = forward::OUTPUT_MAX / 3 * 4 + 65_536;

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Incoming {
    Ready { v: u8, id: String, gen: u64, expires_at: u64 },
    Req { v: u8, id: String, gen: u64, method: String, path: String, headers: BTreeMap<String, String>, body_b64: String, timeout_ms: u64 },
    Cancel { v: u8, id: String, gen: u64 },
}

/// Why the tunnel ended, as the user is told.
enum End {
    User,
    Server(String),
    Lost,
}

fn reply(id: &str, gen: u64, answer: Result<forward::Answer, &'static str>) -> String {
    match answer {
        Ok(a) => {
            let mut out = serde_json::json!({"v": 1, "kind": "res", "id": id, "gen": gen, "status": a.status});
            if let Some(kind) = a.content_type {
                out["type"] = kind.into();
            }
            if !a.body.is_empty() {
                out["body_b64"] = STANDARD.encode(&a.body).into();
            }
            out.to_string()
        }
        Err(reason) => serde_json::json!({"v": 1, "kind": "error", "id": id, "gen": gen, "reason": reason}).to_string(),
    }
}

/// What the user chose is checked once more for every call, and only then does anything go to the local port.
async fn handle(local: &Local, http: &reqwest::Client, method: String, path: String, headers: BTreeMap<String, String>, body_b64: String, timeout_ms: u64) -> Result<forward::Answer, &'static str> {
    if body_b64.len() > INPUT_MAX / 3 * 4 + 4 {
        return Err("local_protocol");
    }
    let body = STANDARD.decode(body_b64.as_bytes()).map_err(|_| "local_protocol")?;
    let pairs: Vec<(&str, &str)> = headers.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect();
    let url = local.validate(&method, &path, &body, &pairs).map_err(|_| "local_protocol")?;
    let owned: Vec<(String, String)> = headers.into_iter().collect();
    // A little less than the relay waits, so the answer about a slow service comes from here.
    let patience = Duration::from_millis(timeout_ms.saturating_sub(40).max(1));
    match tokio::time::timeout(patience, forward::deliver(http, &url, &owned, body)).await {
        Ok(answer) => answer,
        Err(_) => Err("local_timeout"),
    }
}

fn minutes(seconds: u64) -> String {
    match seconds {
        s if s < 120 => format!("{s} seconds"),
        s if s < 7200 => format!("{} minutes", s / 60),
        s => format!("{} hours", s / 3600),
    }
}

fn banner(args: &TunnelArgs, local: &Local, created: &Created) {
    println!("AI SENSE Tunnel");
    println!("Local        http://{}{}", local.address(), args.path);
    println!("Public link  {}", created.public_url);
    if args.public {
        println!("Access       Anyone with the link, POST only");
    } else {
        println!("Access       Callers with the visitor key as a Bearer token, POST only");
    }
    println!("Expires      in {}, or press Ctrl+C to stop", minutes(created.expires_at - created.created_at));
    println!("Report       https://{}/report", control::ZONE);
}

#[cfg(unix)]
fn key_file(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
}

#[cfg(not(unix))]
fn key_file(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new().write(true).create_new(true).open(path)
}

/// Why the port or the path was refused. Git Bash on Windows turns a word that begins with a slash into a place on the
/// disk before the program sees it, and the user cannot tell that from the rule for paths.
fn refused_target(path: &str) -> String {
    if cfg!(windows) && path.as_bytes().get(1) == Some(&b':') {
        return format!("The shell turned the path into {path}. Git Bash does that to a word that begins with a slash. Put MSYS_NO_PATHCONV=1 before the command, or use PowerShell.");
    }
    "The port must be 1024 to 65535, and the path a plain one such as /hooks/demo, without a query.".to_string()
}

pub async fn run(args: TunnelArgs) -> Result<(), String> {
    if args.preview() {
        return Err("Page preview is not open yet. Use --mode webhook.".to_string());
    }
    let local = Local::new(args.port, &args.path, Mode::Webhook).map_err(|_| refused_target(&args.path))?;
    let local = Arc::new(local);
    if !args.public && args.visitor_key_file.is_none() {
        return Err("A private tunnel needs --visitor-key-file FILE, where the key for the caller is written. Use --public to let anyone with the link call it.".to_string());
    }
    // The port is tried by connecting to it. Nothing is sent.
    match tokio::time::timeout(Duration::from_secs(1), TcpStream::connect(local.address())).await {
        Ok(Ok(_)) => {}
        _ => return Err(format!("Nothing answers on {}. Start your service first.", local.address())),
    }

    // From here on the program hears the user, and ends what it has begun before it goes.
    let mut stop = Stop::listen()?;
    let wanted = Wanted::new(args.public, &args.path, args.ttl, args.requests())?;
    let ends = control::endpoints();
    let api = control::client(ends.dial.is_none())?;
    println!("Connecting...");
    // Not cut short by a wish to stop: a tunnel whose answer nobody read could not be ended by anyone.
    let created = control::create(&api, &ends.api, &wanted).await?;

    let mut written = None;
    if let (Some(path), Some(key)) = (&args.visitor_key_file, &wanted.visitor) {
        use std::io::Write;
        let made = key_file(path).and_then(|mut file| file.write_all(key.as_bytes()));
        if made.is_err() {
            control::end(&api, &ends.api, &created.id, &wanted.owner).await;
            return Err(format!("The visitor key could not be written to {} as a new file. The tunnel was ended.", path.display()));
        }
        written = Some(path.clone());
    }

    let outcome = serve(&args, &local, &ends, &wanted, &created, &mut stop).await;
    // Whatever happened, the key file of a private tunnel goes, and the tunnel is ended at the service. The file
    // goes first: that waits for nobody, and a window that is being closed leaves a program only seconds.
    if let Some(path) = written {
        let _ = std::fs::remove_file(path);
    }
    control::end(&api, &ends.api, &created.id, &wanted.owner).await;
    match outcome? {
        End::User => println!("Stopped. The address is closed."),
        End::Server(reason) => match reason.as_str() {
            "expired" => println!("The tunnel's time is up. The address is closed."),
            "exhausted" => println!("The tunnel has delivered what it was opened for. The address is closed."),
            "revoked" => println!("The tunnel was ended. The address is closed."),
            _ => return Err("The connection to AI SENSE closed. The address cannot be opened again: start a new tunnel.".to_string()),
        },
        End::Lost => return Err("The connection to AI SENSE was lost. The address cannot be opened again: start a new tunnel.".to_string()),
    }
    Ok(())
}

/// The one connection of a tunnel, and its generation, once the service has said ready for this very tunnel.
async fn open(ends: &control::Endpoints, wanted: &Wanted, created: &Created) -> Result<(Socket, u64), String> {
    let refused = || "The service did not accept the connection. Start a new tunnel.".to_string();
    // The key goes in a header, to the one host this client knows. A lab build may dial loopback in its place.
    let scheme = if ends.dial.is_some() { "ws" } else { "wss" };
    let mut request = format!("{scheme}://connect.{}/v1/{}", control::ZONE, created.id).into_client_request().map_err(|_| refused())?;
    request.headers_mut().insert("Authorization", HeaderValue::from_str(&format!("Bearer {}", wanted.connector)).map_err(|_| refused())?);
    request.headers_mut().insert("Sec-WebSocket-Protocol", HeaderValue::from_static(PROTOCOL));
    let config = WebSocketConfig::default().max_message_size(Some(MESSAGE_MAX)).max_frame_size(Some(MESSAGE_MAX));

    let mut socket: Socket = match &ends.dial {
        Some(address) => {
            let stream = TcpStream::connect(address.as_str()).await.map_err(|_| refused())?;
            tokio_tungstenite::client_async_with_config(request, MaybeTlsStream::Plain(stream), Some(config)).await.map_err(|_| refused())?.0
        }
        None => tokio_tungstenite::connect_async_with_config(request, Some(config), true).await.map_err(|_| refused())?.0,
    };
    match tokio::time::timeout(Duration::from_secs(15), socket.next()).await {
        Ok(Some(Ok(Message::Text(text)))) => match serde_json::from_str::<Incoming>(text.as_str()) {
            Ok(Incoming::Ready { v: 1, id, gen, expires_at }) if id == created.id && gen >= 1 && expires_at == created.expires_at => Ok((socket, gen)),
            _ => Err(refused()),
        },
        _ => Err(refused()),
    }
}

async fn serve(args: &TunnelArgs, local: &Arc<Local>, ends: &control::Endpoints, wanted: &Wanted, created: &Created, stop: &mut Stop) -> Result<End, String> {
    let (socket, gen) = tokio::select! {
        biased;
        _ = stop.asked() => return Ok(End::User),
        opened = open(ends, wanted, created) => opened?,
    };
    let (mut sink, mut stream) = socket.split();
    // Nothing is shown before the service has said ready for this tunnel.
    banner(args, local, created);

    let http = forward::client()?;
    let (results, mut outbox) = mpsc::channel::<String>(AT_ONCE * 2);
    let mut running: HashMap<String, tokio::task::JoinHandle<()>> = HashMap::new();
    let end = loop {
        running.retain(|_, task| !task.is_finished());
        tokio::select! {
            _ = stop.asked() => break End::User,
            Some(text) = outbox.recv() => {
                // An answer can be large and the connection slow, so the user is heard while it goes.
                let sent = tokio::select! {
                    biased;
                    _ = stop.asked() => break End::User,
                    sent = sink.send(Message::text(text)) => sent,
                };
                if sent.is_err() {
                    break End::Lost;
                }
            }
            incoming = stream.next() => match incoming {
                Some(Ok(Message::Text(text))) => match serde_json::from_str::<Incoming>(text.as_str()) {
                    Ok(Incoming::Req { v: 1, id, gen: g, method, path, headers, body_b64, timeout_ms }) if g == gen && !id.is_empty() && id.len() <= 64 => {
                        if running.len() >= AT_ONCE || running.contains_key(&id) {
                            // Never waited for: this loop is the one that empties the queue. One full of refusals is no relay of ours.
                            if results.try_send(reply(&id, gen, Err("local_protocol"))).is_err() {
                                break End::Lost;
                            }
                            continue;
                        }
                        let (local, http, results, key) = (Arc::clone(local), http.clone(), results.clone(), id.clone());
                        running.insert(key, tokio::spawn(async move {
                            let answer = handle(&local, &http, method, path, headers, body_b64, timeout_ms).await;
                            let _ = results.send(reply(&id, gen, answer)).await;
                        }));
                    }
                    Ok(Incoming::Cancel { v: 1, id, gen: g }) if g == gen => {
                        if let Some(task) = running.remove(&id) {
                            task.abort();
                        }
                    }
                    // Anything else is not this protocol, and a tunnel is not kept open on a guess.
                    _ => break End::Lost,
                },
                Some(Ok(Message::Close(frame))) => break End::Server(frame.map(|f| f.reason.to_string()).unwrap_or_default()),
                Some(Ok(_)) => {}
                Some(Err(_)) | None => break End::Lost,
            }
        }
    };
    for (_, task) in running {
        task.abort();
    }
    if matches!(end, End::User) {
        // A goodbye, and no more than a moment for it: what is left of an answer may still stand in its way.
        let _ = tokio::time::timeout(Duration::from_millis(500), sink.send(Message::Close(None))).await;
    }
    Ok(end)
}

#[cfg(test)]
mod tests {
    use super::refused_target;

    #[test]
    fn a_path_the_shell_has_rewritten_is_told_as_that() {
        let said = refused_target("C:/Program Files/Git/hooks/demo");
        assert_eq!(said.contains("MSYS_NO_PATHCONV=1"), cfg!(windows), "{said}");
        for path in ["/a?x=1", "", "/"] {
            assert!(refused_target(path).starts_with("The port must be 1024 to 65535"), "{path}");
        }
    }
}
