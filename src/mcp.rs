//! Calling Suno's tools over MCP, the streamable HTTP way: one POST per
//! message, the answer as JSON or as a stream of events that ends with it.

use std::time::Duration;

use serde_json::{Value, json};

use crate::auth::{RESOURCE, Session};
use crate::web::{Failure, Payload, Request, Response, Transport};

const PROTOCOL: &str = "2025-06-18";

/// How many times a call nobody answered is made again, and one Suno asked to
/// wait for.
const TRIES: u32 = 5;

/// One run's way to Suno.
pub struct Suno<'a> {
    transport: &'a mut dyn Transport,
    session: Session,
    pause: &'a dyn Fn(Duration),
    /// The conversation, as the server named it, once it is opened.
    conversation: Option<Option<String>>,
    asked: u64,
}

impl<'a> Suno<'a> {
    pub fn new(
        transport: &'a mut dyn Transport,
        session: Session,
        pause: &'a dyn Fn(Duration),
    ) -> Self {
        Self {
            transport,
            session,
            pause,
            conversation: None,
            asked: 0,
        }
    }

    pub fn pause(&self, how_long: Duration) {
        (self.pause)(how_long);
    }

    /// Fetch a file Suno signed an address for. The sign-in is not sent with
    /// it: the address is not Suno's own server, and is enough by itself.
    pub fn file(&mut self, url: &str) -> Result<Vec<u8>, Failure> {
        if !url.starts_with("https://") {
            return Err(Failure::Network(format!("{url} is no address for a file")));
        }
        let answer = self
            .transport
            .send(&Request::new("GET", url))
            .map_err(Failure::Network)?;
        if answer.status != 200 {
            return Err(Failure::Network(format!("the file: {}", answer.status)));
        }
        Ok(answer.body)
    }

    /// Call `tool`, again when no answer came or Suno asks to wait. For calls
    /// that make nothing twice: reads, and those that carry a key of their own.
    pub fn call(&mut self, tool: &str, arguments: &Value) -> Result<Value, Failure> {
        let mut tries = 0;
        loop {
            tries += 1;
            let failed = match self.once(tool, arguments) {
                Err(failed) if tries < TRIES => failed,
                settled => return settled,
            };
            let wait = match &failed {
                Failure::Refused { code, after, .. }
                    if matches!(code.as_str(), "rate_limited" | "concurrency_limit_exceeded") =>
                {
                    after.unwrap_or(u64::from(tries) * 10).clamp(1, 60)
                }
                Failure::Network(_) => u64::from(tries) * 2,
                _ => return Err(failed),
            };
            self.pause(Duration::from_secs(wait));
        }
    }

    /// Call `tool` and take what comes: a call that would do its work twice if
    /// it were made twice.
    pub fn once(&mut self, tool: &str, arguments: &Value) -> Result<Value, Failure> {
        let params = json!({ "name": tool, "arguments": arguments });
        let result = match self.ask("tools/call", &params) {
            // The conversation is over on their side: a new one is opened.
            Err(Failure::Refused { code, .. }) if code == "http_404" => {
                self.conversation = None;
                self.ask("tools/call", &params)?
            }
            settled => settled?,
        };
        read(&result)
    }

    fn ask(&mut self, method: &str, params: &Value) -> Result<Value, Failure> {
        if self.conversation.is_none() {
            self.open()?;
        }
        self.request(method, params).map(|(result, _)| result)
    }

    fn open(&mut self) -> Result<(), Failure> {
        let (_, named) = self.request(
            "initialize",
            &json!({
                "protocolVersion": PROTOCOL,
                "capabilities": {},
                "clientInfo": { "name": "kilna-plugin-suno", "version": env!("CARGO_PKG_VERSION") },
            }),
        )?;
        self.conversation = Some(named);
        self.post(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
            .map(|_| ())
    }

    /// One request and its result, with the conversation the answer names.
    fn request(
        &mut self,
        method: &str,
        params: &Value,
    ) -> Result<(Value, Option<String>), Failure> {
        self.asked += 1;
        let id = self.asked;
        let answer = self.post(&json!({
            "jsonrpc": "2.0", "id": id, "method": method, "params": params,
        }))?;
        let named = answer.header("mcp-session-id").map(str::to_owned);
        let message = message(&answer, id)
            .ok_or_else(|| Failure::Network(format!("{method}: an answer that cannot be read")))?;
        if let Some(error) = message.get("error") {
            return Err(Failure::Refused {
                code: error["code"].to_string(),
                message: error["message"].as_str().unwrap_or_default().to_owned(),
                after: None,
            });
        }
        Ok((message["result"].clone(), named))
    }

    fn post(&mut self, message: &Value) -> Result<Response, Failure> {
        let mut renewed = false;
        loop {
            let access = self.session.access(self.transport)?;
            let mut request = Request::new("POST", RESOURCE)
                .header("Authorization", format!("Bearer {access}"))
                .header("Accept", "application/json, text/event-stream")
                .payload(Payload::Json(message.clone()));
            if let Some(conversation) = &self.conversation {
                request = request.header("MCP-Protocol-Version", PROTOCOL);
                if let Some(named) = conversation {
                    request = request.header("Mcp-Session-Id", named.clone());
                }
            }
            let answer = self.transport.send(&request).map_err(Failure::Network)?;
            match answer.status {
                200..=299 => return Ok(answer),
                401 if !renewed => {
                    renewed = true;
                    self.session.forget_access();
                }
                401 => return Err(Failure::SignedOut),
                500..=599 => return Err(Failure::Network(answer.status.to_string())),
                status => {
                    let body = answer.json();
                    return Err(Failure::Refused {
                        code: body["code"]
                            .as_str()
                            .map_or_else(|| format!("http_{status}"), str::to_owned),
                        message: body["error"]
                            .as_str()
                            .map_or_else(|| status.to_string(), str::to_owned),
                        after: body["retry_after_seconds"].as_u64().or_else(|| {
                            answer
                                .header("retry-after")
                                .and_then(|text| text.parse().ok())
                        }),
                    });
                }
            }
        }
    }
}

/// The answer to request `id` in what came: the body itself, or the event of a
/// stream that carries it.
fn message(answer: &Response, id: u64) -> Option<Value> {
    let is_it = |message: &Value| message["id"].as_u64() == Some(id);
    let streamed = answer
        .header("content-type")
        .is_some_and(|kind| kind.starts_with("text/event-stream"));
    if !streamed {
        return Some(answer.json()).filter(is_it);
    }
    let text = String::from_utf8_lossy(&answer.body).replace("\r\n", "\n");
    text.split("\n\n")
        .filter_map(|event| {
            let data: Vec<&str> = event
                .lines()
                .filter_map(|line| line.strip_prefix("data:"))
                .map(|line| line.strip_prefix(' ').unwrap_or(line))
                .collect();
            serde_json::from_str(&data.join("\n")).ok()
        })
        .find(is_it)
}

/// What a tool answered: its structured content, or the JSON its text opens
/// with - a sentence for the person may follow it.
fn read(result: &Value) -> Result<Value, Failure> {
    let text = result["content"]
        .as_array()
        .and_then(|parts| parts.iter().find_map(|part| part["text"].as_str()))
        .unwrap_or_default();
    let said = match &result["structuredContent"] {
        Value::Object(whole) if !whole.is_empty() => Value::Object(whole.clone()),
        _ => serde_json::Deserializer::from_str(text)
            .into_iter::<Value>()
            .next()
            .and_then(Result::ok)
            .unwrap_or(Value::Null),
    };
    if result["isError"].as_bool() == Some(true) {
        return Err(Failure::Refused {
            code: said["reason"]
                .as_str()
                .or_else(|| said["code"].as_str())
                .unwrap_or("error")
                .to_owned(),
            message: said["error"].as_str().unwrap_or(text).to_owned(),
            after: said["retry_after_seconds"].as_u64(),
        });
    }
    if said.is_null() {
        return Err(Failure::Network(format!(
            "an answer that cannot be read: {}",
            text.chars().take(200).collect::<String>()
        )));
    }
    Ok(said)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(kind: &str, body: &str) -> Response {
        Response {
            status: 200,
            headers: vec![("Content-Type".into(), kind.into())],
            body: body.as_bytes().to_vec(),
        }
    }

    #[test]
    fn an_answer_is_found_in_a_stream_of_events() {
        let body = "event: message\r\ndata: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}\r\n\r\n\
                    event: message\r\ndata: {\"jsonrpc\":\"2.0\",\r\ndata: \"id\":3,\"result\":{}}\r\n\r\n";
        let streamed = answer("text/event-stream; charset=utf-8", body);
        assert_eq!(message(&streamed, 3).unwrap()["id"], 3);
        assert!(message(&streamed, 4).is_none());
        let plain = answer(
            "application/json",
            r#"{"jsonrpc":"2.0","id":1,"result":{}}"#,
        );
        assert!(message(&plain, 1).is_some());
        assert!(message(&plain, 2).is_none(), "an answer to something else");
    }

    #[test]
    fn a_sentence_after_the_json_is_no_part_of_it() {
        let said = read(&json!({
            "content": [{ "type": "text", "text": "{\"clip_ids\":[\"a\",\"b\"]}\nThis made 2 songs." }],
        }))
        .unwrap();
        assert_eq!(said["clip_ids"], json!(["a", "b"]));
        let whole = read(&json!({
            "content": [{ "type": "text", "text": "two songs" }],
            "structuredContent": { "clip_ids": ["c"] },
        }))
        .unwrap();
        assert_eq!(whole["clip_ids"], json!(["c"]));
    }

    #[test]
    fn a_refusal_keeps_sunos_word_and_how_long_to_wait() {
        let text = r#"{"code":"rate_limited","error":"Take a beat.","reason":"rate_limited","retry_after_seconds":1}"#;
        let refused = read(&json!({
            "isError": true, "content": [{ "type": "text", "text": text }],
        }));
        assert_eq!(
            refused,
            Err(Failure::Refused {
                code: "rate_limited".into(),
                message: "Take a beat.".into(),
                after: Some(1)
            })
        );
        let said = read(&json!({ "content": [{ "type": "text", "text": "no JSON here" }] }));
        assert!(matches!(said, Err(Failure::Network(_))));
    }
}
