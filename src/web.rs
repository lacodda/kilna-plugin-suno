//! Requests over the web: one at a time, through a transport a test can stand
//! in for.

use std::time::Duration;

use serde_json::Value;

/// What a request carries.
#[derive(Debug, Clone)]
pub enum Payload {
    Empty,
    Json(Value),
    Form(Vec<(String, String)>),
}

#[derive(Debug, Clone)]
pub struct Request {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub payload: Payload,
}

impl Request {
    pub fn new(method: &'static str, url: impl Into<String>) -> Self {
        Self {
            method,
            url: url.into(),
            headers: Vec::new(),
            payload: Payload::Empty,
        }
    }

    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.to_owned(), value.into()));
        self
    }

    pub fn payload(mut self, payload: Payload) -> Self {
        self.payload = payload;
        self
    }
}

#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
}

/// Where requests go: the web, or a test's stand-in.
pub trait Transport {
    /// Send one request and read its whole answer; `Err` only when no answer
    /// came - an answer with an error status is still an answer.
    fn send(&mut self, request: &Request) -> Result<Response, String>;
}

/// The web, through ureq, every status read as an answer.
pub struct Web {
    agent: ureq::Agent,
}

/// More than a song in any format: a four-minute WAV is 45 MB.
const LARGEST: u64 = 512 * 1024 * 1024;

impl Web {
    pub fn new() -> Self {
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(30)))
            .timeout_recv_response(Some(Duration::from_secs(120)))
            .timeout_recv_body(Some(Duration::from_secs(600)))
            .user_agent(concat!("kilna-plugin-suno/", env!("CARGO_PKG_VERSION")))
            .build();
        Self {
            agent: ureq::Agent::new_with_config(config),
        }
    }
}

impl Transport for Web {
    fn send(&mut self, request: &Request) -> Result<Response, String> {
        let mut builder = ureq::http::Request::builder()
            .method(request.method)
            .uri(&request.url);
        for (name, value) in &request.headers {
            builder = builder.header(name, value);
        }
        let body = match &request.payload {
            Payload::Empty => None,
            Payload::Json(value) => {
                builder = builder.header("Content-Type", "application/json");
                Some(serde_json::to_vec(value).map_err(|cause| cause.to_string())?)
            }
            Payload::Form(pairs) => {
                builder = builder.header("Content-Type", "application/x-www-form-urlencoded");
                Some(form(pairs).into_bytes())
            }
        };
        let answer = match body {
            Some(bytes) => self
                .agent
                .run(builder.body(bytes).map_err(|cause| cause.to_string())?),
            None => self
                .agent
                .run(builder.body(()).map_err(|cause| cause.to_string())?),
        };
        let mut answer = answer.map_err(|cause| cause.to_string())?;
        let status = answer.status().as_u16();
        let headers = answer
            .headers()
            .iter()
            .filter_map(|(name, value)| {
                value
                    .to_str()
                    .ok()
                    .map(|value| (name.as_str().to_owned(), value.to_owned()))
            })
            .collect();
        let body = answer
            .body_mut()
            .with_config()
            .limit(LARGEST)
            .read_to_vec()
            .map_err(|cause| cause.to_string())?;
        Ok(Response {
            status,
            headers,
            body,
        })
    }
}

/// Pairs as a form or a query string, every value escaped.
pub fn form(pairs: &[(String, String)]) -> String {
    pairs
        .iter()
        .map(|(key, value)| format!("{}={}", escape(key), escape(value)))
        .collect::<Vec<_>>()
        .join("&")
}

/// A value escaped for a URL: what is not unreserved is written as bytes.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Why a call did not do what it was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The sign-in is gone, withdrawn or never made.
    SignedOut,
    /// Suno answered no.
    Refused {
        /// Its own word for it: `rate_limited`, `insufficient_credits`.
        code: String,
        message: String,
        /// How long it asks to be left alone, when it says.
        after: Option<u64>,
    },
    /// No answer came, or none that can be read.
    Network(String),
    /// Something on this machine, or in what was asked for.
    Local(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_form_escapes_what_a_url_cannot_hold() {
        let pairs = [("scope".to_owned(), "a:b offline".to_owned())];
        assert_eq!(form(&pairs), "scope=a%3Ab%20offline");
    }
}
