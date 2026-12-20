//! The calls to the API that make and end a tunnel, and the check of what came back before anything connects.
use crate::keys;
use serde::{Deserialize, Serialize};
use std::time::Duration;

pub const API: &str = "https://aisenseapi.com";
pub const ZONE: &str = "tunneltest.net";
pub const COLLECTION: &str = "/services/v1/tunnel";

/// Where the client goes. Fixed in a release build. The lab feature lets the local test chain name loopback.
pub struct Endpoints {
    pub api: String,
    /// A host and port to dial without TLS in place of the connect host. Only the lab feature can set it.
    pub dial: Option<String>,
}

pub fn endpoints() -> Endpoints {
    #[cfg(feature = "lab")]
    if let (Ok(api), Ok(dial)) = (std::env::var("AISENSE_TUNNEL_LAB_API"), std::env::var("AISENSE_TUNNEL_LAB_CONNECT")) {
        return Endpoints { api, dial: Some(dial) };
    }
    Endpoints { api: API.to_string(), dial: None }
}

#[derive(Serialize)]
struct Policy<'a> {
    mode: &'a str,
    access: &'a str,
    path: &'a str,
    ttl_seconds: u32,
    max_requests: u32,
}

#[derive(Serialize)]
struct Proofs {
    owner: String,
    connector: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    visitor: Option<String>,
}

#[derive(Serialize)]
struct Intent<'a> {
    request_id: &'a str,
    policy: Policy<'a>,
    proofs: Proofs,
}

#[derive(Deserialize)]
pub struct Created {
    pub id: String,
    pub hostname: String,
    pub public_url: String,
    pub connect_url: String,
    pub mode: String,
    pub access: String,
    pub created_at: u64,
    pub connect_before: u64,
    pub expires_at: u64,
    pub max_requests: u32,
}

#[derive(Deserialize)]
struct Refusal {
    error: Option<String>,
    fix: Option<String>,
}

/// What the user asked for, and the keys made for it.
pub struct Wanted {
    pub public: bool,
    pub path: String,
    pub ttl_seconds: u32,
    pub max_requests: u32,
    pub owner: String,
    pub connector: String,
    pub visitor: Option<String>,
    pub request_id: String,
}

impl Wanted {
    pub fn new(public: bool, path: &str, ttl_seconds: u32, max_requests: u32) -> Result<Self, String> {
        Ok(Self {
            public,
            path: path.to_string(),
            ttl_seconds,
            max_requests,
            owner: keys::secret()?,
            connector: keys::secret()?,
            visitor: if public { None } else { Some(keys::secret()?) },
            request_id: keys::request_id()?,
        })
    }

    fn access(&self) -> &'static str {
        if self.public { "public" } else { "private" }
    }
}

pub fn client(https_only: bool) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .https_only(https_only)
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .user_agent(concat!("aisense-tunnel/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|_| "The HTTP client could not start.".to_string())
}

async fn refusal(response: reqwest::Response) -> String {
    let status = response.status().as_u16();
    let body = response.bytes().await.unwrap_or_default();
    told(status, &body)
}

/// What the service said and what to do about it, as two sentences. The API ends an error without a full
/// stop, so one is set between the two where it is missing.
fn told(status: u16, body: &[u8]) -> String {
    let Ok(Refusal { error: Some(error), fix }) = serde_json::from_slice::<Refusal>(body) else {
        return format!("The service answered {status}.");
    };
    if error.trim().is_empty() {
        return format!("The service answered {status}.");
    }
    sentences(&error, &fix.unwrap_or_default())
}

pub fn sentences(error: &str, fix: &str) -> String {
    let (error, fix) = (error.trim(), fix.trim());
    let stop = if error.ends_with(['.', '!', '?', ':']) { "" } else { "." };
    if fix.is_empty() { format!("{error}{stop}") } else { format!("{error}{stop} {fix}") }
}

/// Ask for the tunnel. The same request id gives the same tunnel, so a caller may repeat this once.
pub async fn create(http: &reqwest::Client, api: &str, wanted: &Wanted) -> Result<Created, String> {
    let intent = Intent {
        request_id: &wanted.request_id,
        policy: Policy { mode: "webhook", access: wanted.access(), path: &wanted.path, ttl_seconds: wanted.ttl_seconds, max_requests: wanted.max_requests },
        proofs: Proofs {
            owner: keys::verifier(&wanted.owner),
            connector: keys::verifier(&wanted.connector),
            visitor: wanted.visitor.as_deref().map(keys::verifier),
        },
    };
    let body = serde_json::to_vec(&intent).map_err(|_| "The request could not be written.".to_string())?;
    let response = http
        .post(format!("{api}{COLLECTION}"))
        .header("Content-Type", "application/json")
        .body(body)
        .send()
        .await
        .map_err(|_| "The AI SENSE API did not answer. Check the connection and try again.".to_string())?;
    if !matches!(response.status().as_u16(), 200 | 201) {
        return Err(refusal(response).await);
    }
    let unreadable = || "The service gave an answer this client cannot read.".to_string();
    let created: Created = serde_json::from_slice(&response.bytes().await.map_err(|_| unreadable())?).map_err(|_| unreadable())?;
    verify(&created, wanted)?;
    Ok(created)
}

/// End the tunnel. The owner key is the only thing that can.
pub async fn end(http: &reqwest::Client, api: &str, id: &str, owner: &str) -> bool {
    let call = http.delete(format!("{api}{COLLECTION}/{id}")).bearer_auth(owner).send();
    matches!(tokio::time::timeout(Duration::from_secs(5), call).await, Ok(Ok(response)) if response.status().is_success())
}

fn hex32(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The address form the service gives out: aisense-, six lower-case letters or digits, the zone.
pub fn tunnel_host(host: &str) -> bool {
    host.strip_prefix("aisense-")
        .and_then(|rest| rest.strip_suffix(&format!(".{ZONE}")))
        .is_some_and(|label| label.len() == 6 && label.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()))
}

/// The connector key goes to one host only. Whatever the answer says, it must say exactly this.
pub fn connect_url(id: &str) -> String {
    format!("wss://connect.{ZONE}/v1/{id}")
}

/// Nothing connects before the answer is what was asked for, at the addresses this client expects.
pub fn verify(created: &Created, wanted: &Wanted) -> Result<(), String> {
    let good = hex32(&created.id)
        && tunnel_host(&created.hostname)
        && created.public_url == format!("https://{}{}", created.hostname, wanted.path)
        && created.connect_url == connect_url(&created.id)
        && created.mode == "webhook"
        && created.access == wanted.access()
        && created.max_requests == wanted.max_requests
        && created.created_at < created.expires_at
        && created.connect_before <= created.expires_at
        && created.expires_at - created.created_at == u64::from(wanted.ttl_seconds);
    if good { Ok(()) } else { Err("The service answered with a tunnel this client did not ask for. Nothing was connected.".to_string()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair() -> (Created, Wanted) {
        let wanted = Wanted::new(true, "/hooks/demo", 900, 1).unwrap();
        let id = "36de728cd729db0587dc15aa5dd13c8b".to_string();
        let created = Created {
            connect_url: connect_url(&id),
            id,
            hostname: "aisense-k7mx92.tunneltest.net".into(),
            public_url: "https://aisense-k7mx92.tunneltest.net/hooks/demo".into(),
            mode: "webhook".into(),
            access: "public".into(),
            created_at: 1_800_000_000,
            connect_before: 1_800_000_060,
            expires_at: 1_800_000_900,
            max_requests: 1,
        };
        (created, wanted)
    }

    #[test]
    fn the_answer_asked_for_is_accepted() {
        let (created, wanted) = pair();
        assert!(verify(&created, &wanted).is_ok());
    }

    #[test]
    fn the_connector_key_goes_to_no_other_host() {
        for url in [
            "wss://connect.tunneltest.net.example.org/v1/36de728cd729db0587dc15aa5dd13c8b",
            "wss://evil.example/v1/36de728cd729db0587dc15aa5dd13c8b",
            "ws://connect.tunneltest.net/v1/36de728cd729db0587dc15aa5dd13c8b",
            "wss://connect.tunneltest.net/v1/36de728cd729db0587dc15aa5dd13c8b?x=1",
            "wss://connect.tunneltest.net/v1/00000000000000000000000000000000",
        ] {
            let (mut created, wanted) = pair();
            created.connect_url = url.into();
            assert!(verify(&created, &wanted).is_err(), "{url}");
        }
    }

    #[test]
    fn another_address_policy_or_time_is_refused() {
        let bend: [fn(&mut Created); 8] = [
            |c| c.hostname = "aisense-k7mx92.tunneltest.net.example.org".into(),
            |c| c.hostname = "k7mx92.tunneltest.net".into(),
            |c| c.public_url = "https://aisense-k7mx92.tunneltest.net/hooks/other".into(),
            |c| c.id = "36DE728CD729DB0587DC15AA5DD13C8B".into(),
            |c| c.access = "private".into(),
            |c| c.max_requests = 2,
            |c| c.expires_at = 1_800_000_901,
            |c| c.mode = "preview".into(),
        ];
        for change in bend {
            let (mut created, wanted) = pair();
            change(&mut created);
            assert!(verify(&created, &wanted).is_err());
        }
    }

    #[test]
    fn a_refusal_is_told_as_two_sentences() {
        assert_eq!(told(429, br#"{"error":"Too many new tunnels in a short time","fix":"Wait a minute and try again."}"#), "Too many new tunnels in a short time. Wait a minute and try again.");
        assert_eq!(told(404, br#"{"error":"Not found.","fix":"Check the address."}"#), "Not found. Check the address.");
        assert_eq!(told(400, br#"{"error":"No fix here"}"#), "No fix here.");
        assert_eq!(told(400, br#"{"error":"  ","fix":"x"}"#), "The service answered 400.");
        assert_eq!(told(502, b"<html>a page</html>"), "The service answered 502.");
        assert_eq!(told(503, br#"{"fix":"alone"}"#), "The service answered 503.");
    }

    #[test]
    fn a_release_build_names_no_other_service() {
        if cfg!(not(feature = "lab")) {
            std::env::set_var("AISENSE_TUNNEL_LAB_API", "http://127.0.0.1:1");
            std::env::set_var("AISENSE_TUNNEL_LAB_CONNECT", "127.0.0.1:1");
            let e = endpoints();
            assert_eq!(e.api, API);
            assert!(e.dial.is_none());
        }
    }
}
