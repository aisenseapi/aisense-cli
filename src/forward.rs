//! One call to the local service: the port and path the user chose, sent once, and its answer read under a limit.
use std::time::Duration;

pub const OUTPUT_MAX: usize = 5_000_000;

pub struct Answer {
    pub status: u16,
    pub content_type: Option<String>,
    pub body: Vec<u8>,
}

/// The client for loopback alone: no proxy from the environment, no redirect followed, nothing sent twice.
pub fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(1))
        .http1_only()
        .build()
        .map_err(|_| "The local HTTP client could not start.".to_string())
}

/// Deliver the call. The error is one of the reasons the protocol knows, and says nothing of the local service.
pub async fn deliver(http: &reqwest::Client, url: &str, headers: &[(String, String)], body: Vec<u8>) -> Result<Answer, &'static str> {
    let mut request = http.post(url).header("Accept-Encoding", "identity").body(body);
    for (name, value) in headers {
        request = request.header(name.as_str(), value.as_str());
    }
    // A closed port refuses at once on some systems and says nothing on others, and nobody is there in either case.
    let mut response = request.send().await.map_err(|error| if error.is_timeout() && !error.is_connect() { "local_timeout" } else { "local_connect" })?;
    let status = response.status().as_u16();
    // Only a final answer is passed on. A redirect is never followed and never shown.
    if !((200..=299).contains(&status) || (400..=599).contains(&status)) {
        return Err("local_protocol");
    }
    let content_type = response.headers().get(reqwest::header::CONTENT_TYPE).and_then(|value| value.to_str().ok()).map(str::to_owned);
    if response.content_length().is_some_and(|length| length > OUTPUT_MAX as u64) {
        return Err("response_limit");
    }
    let mut bytes = Vec::new();
    while let Some(piece) = response.chunk().await.map_err(|_| "local_protocol")? {
        if piece.len() > OUTPUT_MAX.saturating_sub(bytes.len()) {
            return Err("response_limit");
        }
        bytes.extend_from_slice(&piece);
    }
    Ok(Answer { status, content_type, body: bytes })
}
