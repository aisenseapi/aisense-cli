//! Rust core for a development connector. The only target is the selected
//! loopback port and the one path chosen at the keyboard. No DNS or proxy.
use crate::headers::{body_type, may_pass, BYTES_MAX};
use std::net::{Ipv4Addr, SocketAddrV4};
#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Preview,
    Webhook,
}
pub struct Local {
    addr: SocketAddrV4,
    path: String,
    mode: Mode,
}
type Check<T> = Result<T, &'static str>;
fn allowed_path(p: &str) -> bool {
    p == "/"
        || (p.len() <= 240
            && p.starts_with('/')
            && p[1..].split('/').all(|s| {
                !s.is_empty()
                    && !s.ends_with('.')
                    && !s.starts_with(['.', '~'])
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
            }))
}
impl Local {
    pub fn new(port: u16, path: &str, mode: Mode) -> Check<Self> {
        if port < 1024 || !allowed_path(path) {
            return Err("local policy");
        }
        Ok(Self {
            addr: SocketAddrV4::new(Ipv4Addr::LOCALHOST, port),
            path: path.into(),
            mode,
        })
    }
    pub fn address(&self) -> SocketAddrV4 {
        self.addr
    }
    // The production HTTP library must set Host and Content-Length itself,
    // send the bytes once, refuse redirects, and disable environment proxies.
    pub fn validate(
        &self,
        method: &str,
        path: &str,
        body: &[u8],
        headers: &[(&str, &str)],
    ) -> Check<String> {
        if path != self.path || body.len() > 1_000_000 {
            return Err("different path or size");
        }
        match self.mode {
            Mode::Preview
                if !matches!(method, "GET" | "HEAD") || !body.is_empty() || !headers.is_empty() =>
            {
                return Err("preview")
            }
            Mode::Webhook if method != "POST" => return Err("webhook"),
            _ => (),
        }
        let mut seen = std::collections::HashSet::new();
        let mut size = 0;
        for &(h, v) in headers {
            size += h.len() + v.len();
            if !may_pass(h)
                || !seen.insert(h)
                || size > BYTES_MAX
                || v.len() > 1024
                || v.is_empty()
                || !v.bytes().all(|c| (32..=126).contains(&c))
            {
                return Err("bad header");
            }
            if h == "content-type" && !body_type(v) {
                return Err("bad type");
            }
        }
        if self.mode == Mode::Webhook && !seen.contains("content-type") {
            return Err("missing content type");
        }
        Ok(format!("http://{}{}", self.addr, self.path))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixed_target() {
        let p = Local::new(8080, "/hooks/demo", Mode::Webhook).unwrap();
        assert_eq!(
            p.validate(
                "POST",
                "/hooks/demo",
                b"{}",
                &[("content-type", "application/json")]
            )
            .unwrap(),
            "http://127.0.0.1:8080/hooks/demo"
        );
        assert!(p.validate("POST", "/admin", b"", &[]).is_err());
    }
    #[test]
    fn explicit_route() {
        for path in [
            "//test",
            "/a/..",
            "/a?x=1",
            "/a%2Fb",
            "/a/",
            "/a#b",
            "/.env",
            "https://invalid.test",
        ] {
            assert!(Local::new(8080, path, Mode::Preview).is_err());
        }
        assert!(Local::new(0, "/", Mode::Preview).is_err());
    }
    #[test]
    fn no_credentials() {
        let p = Local::new(9000, "/", Mode::Webhook).unwrap();
        for bad in [
            ("authorization", "demo"),
            ("host", "example.org"),
            ("stripe-signature", "x\nx"),
            ("content-type", "application/json"),
        ] {
            assert!(p
                .validate(
                    "POST",
                    "/",
                    b"{}",
                    &[("content-type", "application/json"), bad]
                )
                .is_err());
        }
    }
    #[test]
    fn many_headers_share_one_limit() {
        let p = Local::new(9000, "/", Mode::Webhook).unwrap();
        let (names, value): (Vec<String>, _) = ((0..9).map(|n| format!("x-{n}-signature")).collect(), "v".repeat(1000));
        let call = |count: usize| {
            let mut headers = vec![("content-type", "application/x-www-form-urlencoded")];
            headers.extend(names.iter().take(count).map(|name| (name.as_str(), value.as_str())));
            p.validate("POST", "/", b"a=1", &headers).is_ok()
        };
        assert!(call(8) && !call(9));
    }
    #[test]
    fn preview_read_only() {
        let p = Local::new(8080, "/", Mode::Preview).unwrap();
        assert!(p.validate("GET", "/", b"", &[]).is_ok());
        assert!(p.validate("HEAD", "/", b"", &[]).is_ok());
        assert!(p.validate("POST", "/", b"", &[]).is_err());
        assert!(p.validate("GET", "/", b"x", &[]).is_err());
    }
    #[test]
    fn size_cap() {
        let p = Local::new(8080, "/", Mode::Webhook).unwrap();
        assert!(p
            .validate(
                "POST",
                "/",
                &vec![0; 1_000_001],
                &[("content-type", "text/plain")]
            )
            .is_err());
    }
}
