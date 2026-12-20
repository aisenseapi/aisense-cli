//! Which headers, and which kinds of body, may reach the local service. The service picks from headers.txt, a list of
//! known senders that can grow there without a new program. This is the program's own bound, for a relay that is not to
//! be trusted: webhooks name their headers with the words below. A header that tells a framework how to read a call,
//! such as X-HTTP-Method-Override, X-Original-URL or X-Forwarded-For, has none of them and never reaches the port.

/// One of these stands as a word of its own in the name.
const WORDS: [&str; 10] = ["signature", "hmac", "sig", "webhook", "hook", "event", "eventsub", "topic", "delivery", "timestamp"];
/// Senders whose other headers have none of the words.
const BEGINNINGS: [&str; 7] = ["x-gitlab-", "x-shopify-", "x-slack-", "x-telegram-", "i-twilio-", "paypal-", "svix-"];
const NAMES: [&str; 4] = ["content-type", "idempotency-key", "x-request-uuid", "x-attempt-number"];
/// What a gateway vouches for to the code behind it, which nobody outside may say: x-apigateway-event has a word above.
const NEVER: [&str; 2] = ["x-apigateway-", "x-amz"];

/// All names and values of one call together.
pub const BYTES_MAX: usize = 8192;

pub fn may_pass(name: &str) -> bool {
    name.len() <= 64
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !NEVER.iter().any(|start| name.starts_with(start))
        && (NAMES.contains(&name) || BEGINNINGS.iter().any(|start| name.starts_with(start)) || name.split('-').any(|word| WORDS.contains(&word)))
}

/// JSON in any of its forms, a form, plain text or bytes.
pub fn body_type(value: &str) -> bool {
    let mime = value.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    matches!(mime.as_str(), "application/json" | "text/plain" | "application/octet-stream" | "application/x-www-form-urlencoded")
        || mime.strip_prefix("application/").and_then(|rest| rest.strip_suffix("+json")).is_some_and(|name| {
            !name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-.+".contains(&b))
        })
}

#[cfg(test)]
mod tests {
    use super::{body_type, may_pass};

    #[test]
    fn every_header_the_service_passes_on_is_inside_the_bound() {
        let names: Vec<&str> = include_str!("headers.txt").lines().filter(|line| !line.is_empty() && !line.starts_with('#')).collect();
        assert!(names.len() > 80, "{}", names.len());
        for name in &names {
            assert!(may_pass(name), "{name}");
            assert_eq!(names.iter().filter(|other| other == &name).count(), 1, "{name}");
        }
    }

    #[test]
    fn what_changes_how_a_call_is_read_never_passes() {
        for name in [
            "authorization", "cookie", "host", "content-length", "transfer-encoding", "connection", "expect", "origin", "referer", "forwarded",
            "x-forwarded-for", "x-forwarded-host", "x-forwarded-proto", "x-real-ip", "x-client-ip", "true-client-ip", "cf-connecting-ip", "proxy",
            "proxy-authorization", "x-http-method-override", "x-http-method", "x-method-override", "x-original-url", "x-rewrite-url", "x-original-uri",
            "x-middleware-subrequest", "next-action", "x-csrf-token", "x-requested-with", "x-sendfile", "x-accel-redirect", "x-api-key",
            "x-apigateway-event", "x-apigateway-context", "x-amzn-event", "X-Hub-Signature-256", "x-signature\r\nhost", "x_signature", "x-events", "",
        ] {
            assert!(!may_pass(name), "{name}");
        }
        assert!(!may_pass(&format!("x-{}-signature", "a".repeat(60))));
    }

    #[test]
    fn a_body_is_json_a_form_text_or_bytes() {
        for good in ["application/json", "Application/JSON; charset=utf-8", "application/cloudevents+json", "application/vnd.api+json", "text/plain", "application/octet-stream", "application/x-www-form-urlencoded"] {
            assert!(body_type(good), "{good}");
        }
        for bad in ["", "text/html", "image/png", "application/xml", "multipart/form-data; boundary=x", "application/+json", "application/a b+json", "text/x+json", "json"] {
            assert!(!body_type(bad), "{bad}");
        }
    }
}
