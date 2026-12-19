//! Signing in to Suno, and staying signed in.
//!
//! The official Suno MCP takes a program in by OAuth: it says which server
//! signs people in, that server registers the program on the spot, and the
//! person allows it on Suno's own page in their browser. The code comes back to
//! a port on 127.0.0.1 this run listens on and is traded for a token, with PKCE
//! so a code caught on the way is worth nothing. The plugin holds no key of its
//! own and never sees a password.
//!
//! The token is kept in the folder kilna hands the plugin for this machine -
//! one Suno account serves every space - and never in a space, which is copied
//! and moved.

use std::fs::File;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::web::{Failure, Payload, Request, Transport, form};
use crate::words::Words;

/// The server this plugin talks to, and what a token is asked for.
pub const RESOURCE: &str = "https://api.suno.com/mcp";
/// Where that server says who signs people in (RFC 9728).
const RESOURCE_METADATA: &str = "https://api.suno.com/.well-known/oauth-protected-resource/mcp";

/// What a sign-in asks for: making songs on the account's credits, reading and
/// filing them, and downloading the ones the person keeps.
const SCOPES: [&str; 8] = [
    "api:v0",
    "profile:read",
    "credits:spend",
    "library:read",
    "library:search",
    "library:write",
    "download",
    "offline_access",
];

/// Where Suno signs people in.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Server {
    authorize: String,
    token: String,
    register: String,
    scopes: Vec<String>,
}

/// Only Suno's own addresses: what a page at the resource names is where the
/// person's browser is sent and where their token goes.
fn is_sunos(url: &str) -> bool {
    url.strip_prefix("https://")
        .and_then(|rest| rest.split(['/', '?', '#']).next())
        .is_some_and(|host| host == "suno.com" || host.ends_with(".suno.com"))
}

/// The address an authorization server describes itself at (RFC 8414): the
/// well-known part goes between its host and its path.
fn described_at(issuer: &str) -> Option<String> {
    let rest = issuer.strip_prefix("https://")?;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let path = path.trim_end_matches('/');
    let slash = if path.is_empty() { "" } else { "/" };
    Some(format!(
        "https://{host}/.well-known/oauth-authorization-server{slash}{path}"
    ))
}

impl Server {
    fn find(transport: &mut dyn Transport) -> Result<Self, Failure> {
        let mut read = |url: &str| -> Result<Value, Failure> {
            let answer = transport
                .send(&Request::new("GET", url).header("Accept", "application/json"))
                .map_err(Failure::Network)?;
            if answer.status != 200 {
                return Err(Failure::Network(format!("{url}: {}", answer.status)));
            }
            Ok(answer.json())
        };
        let resource = read(RESOURCE_METADATA)?;
        let issuer = resource["authorization_servers"][0]
            .as_str()
            .filter(|issuer| is_sunos(issuer))
            .ok_or_else(|| Failure::Network("Suno names no sign-in server".into()))?;
        let described = described_at(issuer)
            .ok_or_else(|| Failure::Network("Suno names no sign-in server".into()))?;
        let server = read(&described)?;
        let place = |key: &str| {
            server[key]
                .as_str()
                .filter(|url| is_sunos(url))
                .map(str::to_owned)
                .ok_or_else(|| Failure::Network(format!("Suno's sign-in server names no {key}")))
        };
        let supported: Vec<&str> = resource["scopes_supported"]
            .as_array()
            .map(|all| all.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        Ok(Self {
            authorize: place("authorization_endpoint")?,
            token: place("token_endpoint")?,
            register: place("registration_endpoint")?,
            scopes: SCOPES
                .iter()
                .filter(|scope| supported.is_empty() || supported.contains(scope))
                .map(|scope| (*scope).to_owned())
                .collect(),
        })
    }
}

/// The sign-in, as the plugin keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Token {
    /// What Suno registered this plugin as when it was signed in.
    pub client: String,
    /// Where it is renewed.
    pub endpoint: String,
    pub refresh: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access: Option<String>,
    /// When `access` runs out, in seconds since 1970.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires: Option<i64>,
}

impl Token {
    fn path(machine: &Path) -> PathBuf {
        machine.join("token.json")
    }

    pub fn load(machine: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(Self::path(machine)).ok()?;
        serde_json::from_str(&text).ok()
    }

    /// Keep it, whole or not at all, readable by this user alone where the
    /// system can say so.
    pub fn save(&self, machine: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(machine)?;
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        let landing = machine.join("token.json.part");
        write_private(&landing, text.as_bytes())?;
        std::fs::rename(&landing, Self::path(machine))
    }

    #[cfg(test)]
    pub fn example() -> Self {
        Self {
            client: "client".to_owned(),
            endpoint: "https://auth.suno.com/token/".to_owned(),
            refresh: "refresh".to_owned(),
            access: Some("access".to_owned()),
            expires: Some(i64::MAX / 2),
        }
    }
}

#[cfg(unix)]
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(bytes)
}

#[cfg(not(unix))]
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::write(path, bytes)
}

/// Hold `name` in the machine's folder, waiting while another run of this
/// plugin holds it: kilna runs several at once over a batch. Let go when the
/// file is dropped, or the run dies.
pub fn hold(machine: &Path, name: &str) -> Result<File, Failure> {
    let said = |cause: std::io::Error| Failure::Local(cause.to_string());
    std::fs::create_dir_all(machine).map_err(said)?;
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(machine.join(name))
        .map_err(said)?;
    file.lock().map_err(said)?;
    Ok(file)
}

fn now_seconds() -> i64 {
    jiff::Timestamp::now().as_second()
}

/// A sign-in in use: renewed when its access runs out, and kept again where it
/// came from.
#[derive(Debug)]
pub struct Session {
    token: Token,
    machine: PathBuf,
    /// The access Suno turned away: no good, whatever its time says.
    turned_away: Option<String>,
}

impl Session {
    pub fn new(token: Token, machine: PathBuf) -> Self {
        Self {
            token,
            machine,
            turned_away: None,
        }
    }

    /// The sign-in of this machine, if there is one.
    pub fn of(machine: &Path) -> Result<Self, Failure> {
        Token::load(machine)
            .map(|token| Self::new(token, machine.to_owned()))
            .ok_or(Failure::SignedOut)
    }

    /// The access token, when it is good for the next minute at least.
    fn good(&self) -> Option<&String> {
        self.token
            .access
            .as_ref()
            .filter(|access| self.turned_away.as_ref() != Some(*access))
            .filter(|_| self.token.expires.is_some_and(|at| at > now_seconds() + 60))
    }

    /// An access token to call with.
    pub fn access(&mut self, transport: &mut dyn Transport) -> Result<String, Failure> {
        if self.good().is_none() {
            self.renew(transport)?;
        }
        self.good().cloned().ok_or(Failure::SignedOut)
    }

    /// Suno turned the access away before its time: the next call renews it.
    pub fn forget_access(&mut self) {
        self.turned_away = self.token.access.take();
    }

    /// Renew the sign-in, one run at a time: a renewal may end the refresh
    /// token it was made with, and a second run renewing with the old one
    /// would be signed out.
    fn renew(&mut self, transport: &mut dyn Transport) -> Result<(), Failure> {
        let _alone = hold(&self.machine, "token.lock")?;
        if let Some(kept) = Token::load(&self.machine) {
            self.token = kept;
            if self.good().is_some() {
                return Ok(());
            }
        }
        let request =
            Request::new("POST", self.token.endpoint.clone()).payload(Payload::Form(vec![
                ("grant_type".into(), "refresh_token".into()),
                ("refresh_token".into(), self.token.refresh.clone()),
                ("client_id".into(), self.token.client.clone()),
                ("resource".into(), RESOURCE.into()),
            ]));
        let answer = transport.send(&request).map_err(Failure::Network)?;
        if answer.status == 400 || answer.status == 401 {
            return Err(Failure::SignedOut);
        }
        if answer.status >= 300 {
            return Err(Failure::Network(format!("sign-in: {}", answer.status)));
        }
        let body = answer.json();
        let access = body["access_token"].as_str().ok_or(Failure::SignedOut)?;
        self.token.access = Some(access.to_owned());
        self.token.expires = Some(now_seconds() + body["expires_in"].as_i64().unwrap_or(3600));
        if let Some(refresh) = body["refresh_token"].as_str() {
            refresh.clone_into(&mut self.token.refresh);
        }
        // One that cannot be kept is the last word of a refresh token that may
        // be spent: said, rather than found out on the next run.
        self.token
            .save(&self.machine)
            .map_err(|cause| Failure::Local(cause.to_string()))
    }
}

/// Random bytes as URL-safe text.
pub fn random(bytes: usize) -> Result<String, Failure> {
    let mut buffer = vec![0u8; bytes];
    getrandom::fill(&mut buffer).map_err(|cause| Failure::Local(cause.to_string()))?;
    Ok(URL_SAFE_NO_PAD.encode(buffer))
}

/// The PKCE challenge of a verifier.
fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// Register this plugin with Suno for the sign-in being made (RFC 7591), under
/// the address its answer comes back to.
fn register(
    transport: &mut dyn Transport,
    server: &Server,
    redirect: &str,
) -> Result<String, Failure> {
    let request = Request::new("POST", server.register.clone())
        .header("Accept", "application/json")
        .payload(Payload::Json(json!({
            "client_name": "kilna",
            "client_uri": "https://github.com/lacodda/kilna-plugin-suno",
            "redirect_uris": [redirect],
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": "none",
            "scope": server.scopes.join(" "),
        })));
    let answer = transport.send(&request).map_err(Failure::Network)?;
    let body = answer.json();
    body["client_id"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| Failure::Refused {
            code: body["error"].as_str().unwrap_or("registration").to_owned(),
            message: body["error_description"]
                .as_str()
                .map_or_else(|| answer.status.to_string(), str::to_owned),
            after: None,
        })
}

/// What came back to the loopback port.
#[derive(Debug, PartialEq, Eq)]
enum Came {
    Code {
        code: String,
        state: String,
    },
    Refused(String),
    /// Anything else the browser asks for: the icon, a stray request.
    Other,
}

/// Read the request line of what the browser sent.
fn came(request: &str) -> Came {
    let target = request
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or_default();
    let Some((_, query)) = target.split_once('?') else {
        return Came::Other;
    };
    let mut code = None;
    let mut state = String::new();
    let mut error = None;
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let value = unescape(value);
        match key {
            "code" => code = Some(value),
            "state" => state = value,
            "error" => error = Some(value),
            _ => {}
        }
    }
    match (code, error) {
        (_, Some(error)) => Came::Refused(error),
        (Some(code), None) => Came::Code { code, state },
        (None, None) => Came::Other,
    }
}

fn unescape(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'+' => out.push(b' '),
            b'%' if at + 2 < bytes.len() => {
                let hex = |byte: u8| char::from(byte).to_digit(16);
                match (hex(bytes[at + 1]), hex(bytes[at + 2])) {
                    (Some(high), Some(low)) => {
                        out.push((high * 16 + low) as u8);
                        at += 2;
                    }
                    _ => out.push(b'%'),
                }
            }
            byte => out.push(byte),
        }
        at += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn answer_browser(mut stream: TcpStream, status: &str, text: &str) {
    let page = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>kilna</title></head>\
         <body style=\"font:16px system-ui,sans-serif;margin:4rem auto;max-width:32rem\"><p>{}</p></body></html>",
        text.replace('&', "&amp;").replace('<', "&lt;")
    );
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
        page.len()
    );
    let _ = stream.flush();
}

fn read_head(stream: &mut TcpStream) -> String {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut head = Vec::new();
    let mut buffer = [0u8; 2048];
    while !head.windows(4).any(|four| four == b"\r\n\r\n") && head.len() < 16 * 1024 {
        match stream.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => head.extend_from_slice(&buffer[..read]),
        }
    }
    String::from_utf8_lossy(&head).into_owned()
}

/// Wait on the loopback port for the code Suno hands back, until `deadline`.
fn wait_for_code(
    listener: &TcpListener,
    state: &str,
    deadline: Instant,
    words: Words,
) -> Result<String, Failure> {
    listener
        .set_nonblocking(true)
        .map_err(|cause| Failure::Local(cause.to_string()))?;
    loop {
        match listener.accept() {
            Ok((mut stream, _)) => match came(&read_head(&mut stream)) {
                Came::Code { code, state: given } if given == state => {
                    answer_browser(stream, "200 OK", &words.page_signed_in());
                    return Ok(code);
                }
                Came::Refused(why) => {
                    let said = words.sign_in_refused(&why);
                    answer_browser(stream, "200 OK", &said);
                    return Err(Failure::Local(said));
                }
                // A code for another sign-in, or no code at all: not this one.
                _ => answer_browser(stream, "404 Not Found", ""),
            },
            Err(cause) if cause.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return Err(Failure::Local(words.sign_in_timed_out()));
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(cause) => return Err(Failure::Local(cause.to_string())),
        }
    }
}

/// Sign in: the browser is opened on Suno's own page, and the code that comes
/// back is traded for a token.
pub fn sign_in(
    transport: &mut dyn Transport,
    words: Words,
    open: &dyn Fn(&str) -> Result<(), String>,
    within: Duration,
) -> Result<Token, Failure> {
    let server = Server::find(transport)?;
    let listener =
        TcpListener::bind("127.0.0.1:0").map_err(|cause| Failure::Local(cause.to_string()))?;
    let port = listener
        .local_addr()
        .map_err(|cause| Failure::Local(cause.to_string()))?
        .port();
    let redirect = format!("http://127.0.0.1:{port}/callback");
    let client = register(transport, &server, &redirect)?;
    let verifier = random(32)?;
    let state = random(16)?;
    let query = form(&[
        ("response_type".into(), "code".into()),
        ("client_id".into(), client.clone()),
        ("redirect_uri".into(), redirect.clone()),
        ("scope".into(), server.scopes.join(" ")),
        ("state".into(), state.clone()),
        ("code_challenge".into(), challenge(&verifier)),
        ("code_challenge_method".into(), "S256".into()),
        ("resource".into(), RESOURCE.into()),
    ]);
    let url = format!("{}?{query}", server.authorize);
    open(&url).map_err(|why| Failure::Local(format!("{why}: {url}")))?;
    let code = wait_for_code(&listener, &state, Instant::now() + within, words)?;

    let request = Request::new("POST", server.token.clone()).payload(Payload::Form(vec![
        ("grant_type".into(), "authorization_code".into()),
        ("code".into(), code),
        ("client_id".into(), client.clone()),
        ("redirect_uri".into(), redirect),
        ("code_verifier".into(), verifier),
        ("resource".into(), RESOURCE.into()),
    ]));
    let answer = transport.send(&request).map_err(Failure::Network)?;
    let body = answer.json();
    let (Some(access), Some(refresh)) = (
        body["access_token"].as_str(),
        body["refresh_token"].as_str(),
    ) else {
        return Err(Failure::Refused {
            code: body["error"].as_str().unwrap_or("token").to_owned(),
            message: body["error_description"]
                .as_str()
                .map_or_else(|| answer.status.to_string(), str::to_owned),
            after: None,
        });
    };
    Ok(Token {
        client,
        endpoint: server.token,
        refresh: refresh.to_owned(),
        access: Some(access.to_owned()),
        expires: Some(now_seconds() + body["expires_in"].as_i64().unwrap_or(3600)),
    })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::web::Response;

    fn answer(status: u16, body: &Value) -> Response {
        Response {
            status,
            headers: Vec::new(),
            body: body.to_string().into_bytes(),
        }
    }

    /// Answers each address with what it holds, and keeps what was sent.
    struct Places {
        sent: Vec<Request>,
        token: Response,
        issuer: &'static str,
    }

    impl Places {
        fn new(token: Response) -> Self {
            Self {
                sent: Vec::new(),
                token,
                issuer: "https://auth.suno.com/oauth",
            }
        }
    }

    impl Transport for Places {
        fn send(&mut self, request: &Request) -> Result<Response, String> {
            self.sent.push(request.clone());
            Ok(match request.url.as_str() {
                RESOURCE_METADATA => answer(
                    200,
                    &json!({
                        "authorization_servers": [self.issuer],
                        "scopes_supported": ["api:v0", "credits:spend", "offline_access"],
                    }),
                ),
                "https://auth.suno.com/.well-known/oauth-authorization-server/oauth" => answer(
                    200,
                    &json!({
                        "authorization_endpoint": "https://auth.suno.com/authorize/",
                        "token_endpoint": "https://auth.suno.com/token/",
                        "registration_endpoint": "https://auth.suno.com/register/",
                    }),
                ),
                "https://auth.suno.com/register/" => answer(201, &json!({ "client_id": "c-1" })),
                "https://auth.suno.com/token/" => self.token.clone(),
                other => return Err(format!("nothing at {other}")),
            })
        }
    }

    /// The person's browser: goes where it is sent and comes back with a code.
    fn allow(url: &str) {
        let field = |name: &str| {
            url.split(['?', '&'])
                .find_map(|pair| pair.strip_prefix(&format!("{name}=")))
                .map(unescape)
                .unwrap()
        };
        let redirect = field("redirect_uri");
        let state = field("state");
        let host = redirect
            .strip_prefix("http://")
            .and_then(|rest| rest.split('/').next())
            .unwrap()
            .to_owned();
        std::thread::spawn(move || {
            let mut stream = TcpStream::connect(host).unwrap();
            write!(
                stream,
                "GET /callback?code=the-code&state={state} HTTP/1.1\r\n\r\n"
            )
            .unwrap();
            let mut page = String::new();
            let _ = stream.read_to_string(&mut page);
        });
    }

    #[test]
    fn a_sign_in_registers_asks_the_person_and_trades_the_code() {
        let mut places = Places::new(answer(
            200,
            &json!({ "access_token": "a", "refresh_token": "r", "expires_in": 60 }),
        ));
        let opened = RefCell::new(String::new());
        let token = sign_in(
            &mut places,
            Words::En,
            &|url| {
                *opened.borrow_mut() = url.to_owned();
                allow(url);
                Ok(())
            },
            Duration::from_secs(10),
        )
        .unwrap();

        assert_eq!(token.client, "c-1");
        assert_eq!(token.refresh, "r");
        let opened = opened.borrow();
        assert!(opened.starts_with("https://auth.suno.com/authorize/?"));
        // Only what the server knows is asked for.
        assert!(opened.contains("scope=api%3Av0%20credits%3Aspend%20offline_access"));
        assert!(opened.contains("code_challenge_method=S256"));
        let Payload::Form(traded) = &places.sent.last().unwrap().payload else {
            panic!("the code is traded by a form");
        };
        let field = |name: &str| &traded.iter().find(|(key, _)| key == name).unwrap().1;
        assert_eq!(field("code"), "the-code");
        assert!(opened.contains(&format!(
            "code_challenge={}",
            challenge(field("code_verifier"))
        )));
    }

    /// A resource naming a server that is not Suno's sends nobody there.
    #[test]
    fn a_sign_in_goes_to_sunos_addresses_alone() {
        let mut places = Places::new(answer(200, &json!({})));
        places.issuer = "https://auth.suno.com.example.org/oauth";
        let refused = sign_in(
            &mut places,
            Words::En,
            &|_| panic!("the browser is not opened"),
            Duration::from_secs(1),
        );
        assert!(matches!(refused, Err(Failure::Network(_))));
        assert_eq!(places.sent.len(), 1);
        assert!(!is_sunos("http://suno.com/"));
        assert!(!is_sunos("https://notsuno.com/"));
        assert!(is_sunos("https://studio-api-prod.suno.com/token/"));
    }

    #[test]
    fn a_renewal_keeps_the_new_refresh_token() {
        let machine = tempfile::tempdir().unwrap();
        let mut places = Places::new(answer(
            200,
            &json!({ "access_token": "a2", "refresh_token": "r2", "expires_in": 3600 }),
        ));
        let stale = Token {
            expires: Some(0),
            ..Token::example()
        };
        let mut session = Session::new(stale, machine.path().to_owned());
        assert_eq!(session.access(&mut places).unwrap(), "a2");
        assert_eq!(Token::load(machine.path()).unwrap().refresh, "r2");
        // Good for an hour: the next call asks nobody.
        assert_eq!(session.access(&mut places).unwrap(), "a2");
        assert_eq!(places.sent.len(), 1);
    }

    #[test]
    fn a_withdrawn_sign_in_is_signed_out_unless_another_run_renewed_it() {
        let machine = tempfile::tempdir().unwrap();
        let mut places = Places::new(answer(400, &json!({ "error": "invalid_grant" })));
        let stale = Token {
            expires: Some(0),
            ..Token::example()
        };
        stale.save(machine.path()).unwrap();
        let mut session = Session::new(stale.clone(), machine.path().to_owned());
        assert_eq!(session.access(&mut places), Err(Failure::SignedOut));

        Token {
            refresh: "newer".into(),
            access: Some("theirs".into()),
            ..Token::example()
        }
        .save(machine.path())
        .unwrap();
        let mut session = Session::new(stale, machine.path().to_owned());
        assert_eq!(session.access(&mut places).unwrap(), "theirs");
        assert_eq!(places.sent.len(), 1, "theirs is used, not renewed again");
    }

    /// An access turned away before its time is not offered again, though the
    /// folder still holds it.
    #[test]
    fn an_access_turned_away_is_renewed() {
        let machine = tempfile::tempdir().unwrap();
        let mut places = Places::new(answer(
            200,
            &json!({ "access_token": "a2", "expires_in": 3600 }),
        ));
        Token::example().save(machine.path()).unwrap();
        let mut session = Session::of(machine.path()).unwrap();
        assert_eq!(session.access(&mut places).unwrap(), "access");
        session.forget_access();
        assert_eq!(session.access(&mut places).unwrap(), "a2");
        assert_eq!(Token::load(machine.path()).unwrap().refresh, "refresh");
    }

    #[test]
    fn what_the_browser_brings_back_is_read() {
        assert_eq!(
            came("GET /callback?state=s%2D1&code=a+b HTTP/1.1"),
            Came::Code {
                code: "a b".into(),
                state: "s-1".into()
            }
        );
        assert_eq!(
            came("GET /callback?error=access_denied HTTP/1.1"),
            Came::Refused("access_denied".into())
        );
        assert_eq!(came("GET /favicon.ico HTTP/1.1"), Came::Other);
    }
}
