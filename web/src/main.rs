//! zoneweb: phone control for hobbes. Serves one page on the home network
//! and passes its requests to zoned over zoned's socket, like the touch
//! screen does. It never touches the relays itself, and zoned still checks
//! every request (zone numbers, the 60-minute cap, program rules).
//!
//!   zoneweb [address]     default 0.0.0.0:80
//!
//! Every request except the page and the login needs a session cookie from
//! logging in with the PIN (see auth.rs) and an `X-Hobbes: 1` header, which
//! other web sites can't add, so they can't send commands through a
//! logged-in phone's browser.

mod auth;
mod http;

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use auth::{Auth, LoginError};
use http::{Request, Response};
use zoned::pin::PIN_FILE;
use zoned::protocol::{self, SOCKET};

const SESSIONS_FILE: &str = "/data/sprinkler/web-sessions";
const COOKIE: &str = "hobbes_session";
const PAGE: &str = include_str!("../static/index.html");

fn main() {
    let addr = std::env::args().nth(1).unwrap_or_else(|| "0.0.0.0:80".into());
    let listener = match TcpListener::bind(&addr) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("zoneweb: can't listen on {addr}: {e}");
            std::process::exit(1);
        }
    };
    let auth = Arc::new(Mutex::new(Auth::new(Path::new(PIN_FILE), Path::new(SESSIONS_FILE))));
    eprintln!("zoneweb: listening on {addr}");
    for stream in listener.incoming().flatten() {
        let auth = auth.clone();
        std::thread::spawn(move || serve(stream, &auth));
    }
}

fn serve(mut stream: TcpStream, auth: &Mutex<Auth>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let peer = stream.peer_addr().map(|a| a.ip().to_string()).unwrap_or_default();
    let response = match http::read_request(&mut stream) {
        Ok(req) => route(&req, auth, &peer),
        Err(_) => return,
    };
    let _ = http::write_response(&mut stream, &response);
}

fn route(req: &Request, auth: &Mutex<Auth>, peer: &str) -> Response {
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/") => Response {
            status: 200,
            content_type: "text/html; charset=utf-8",
            body: PAGE.into(),
            headers: vec![(
                "Content-Security-Policy",
                "default-src 'self'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:".into(),
            )],
        },
        ("POST", path) if path.starts_with("/api/") => {
            if req.header("x-hobbes") != Some("1") {
                return Response::error(403, "missing X-Hobbes header");
            }
            let token = req.cookie(COOKIE).unwrap_or("");
            match path {
                "/api/login" => login(req, auth, peer),
                "/api/logout" => {
                    auth.lock().unwrap().logout(token);
                    let mut r = Response::json(200, r#"{"ok":true}"#);
                    r.headers.push(("Set-Cookie", format!("{COOKIE}=; Path=/; Max-Age=0; HttpOnly; SameSite=Strict")));
                    r
                }
                "/api/zoned" if auth.lock().unwrap().check(token) => forward(&req.body),
                "/api/zoned" => Response::error(401, "log in with the PIN"),
                _ => Response::error(404, "no such request"),
            }
        }
        _ => Response::error(404, "not found"),
    }
}

fn login(req: &Request, auth: &Mutex<Auth>, peer: &str) -> Response {
    // Through the nginx proxy on plato, the real address is in X-Real-IP.
    // Only used for the log, so it doesn't matter that it could be faked.
    let who = match req.header("x-real-ip") {
        Some(ip) => format!("{ip} (via {peer})"),
        None => peer.to_string(),
    };
    // Over https (through the proxy) the cookie must never go out over http.
    let secure = if req.header("x-forwarded-proto") == Some("https") { "; Secure" } else { "" };
    let pin = serde_json::from_slice::<serde_json::Value>(&req.body)
        .ok()
        .and_then(|v| v["pin"].as_str().map(String::from))
        .unwrap_or_default();
    let result = auth.lock().unwrap().login(&pin, Instant::now());
    match result {
        Ok(token) => {
            eprintln!("zoneweb: phone logged in from {who}");
            let mut r = Response::json(200, r#"{"ok":true}"#);
            r.headers.push((
                "Set-Cookie",
                format!("{COOKIE}={token}; Path=/; Max-Age=31536000; HttpOnly; SameSite=Strict{secure}"),
            ));
            r
        }
        Err(LoginError::WrongPin) => {
            eprintln!("zoneweb: wrong PIN from {who}");
            Response::error(401, "Wrong PIN")
        }
        Err(LoginError::Locked(secs)) => {
            let wait = if secs > 90 { format!("{} minutes", secs.div_ceil(60)) } else { format!("{secs} seconds") };
            Response::error(429, &format!("Too many wrong PINs. Try again in {wait}."))
        }
        Err(LoginError::NoPin) => Response::error(500, "No PIN is set up on hobbes"),
    }
}

/// Check the request is one zoned understands, then pass it on.
fn forward(body: &[u8]) -> Response {
    let req = match serde_json::from_slice::<protocol::Request>(body) {
        Ok(r) => r,
        Err(e) => return Response::error(400, &format!("bad request: {e}")),
    };
    let line = serde_json::to_string(&req).expect("request serializes");
    let reply = (|| -> std::io::Result<String> {
        let mut s = UnixStream::connect(SOCKET)?;
        s.set_read_timeout(Some(Duration::from_secs(3)))?;
        s.set_write_timeout(Some(Duration::from_secs(3)))?;
        writeln!(s, "{line}")?;
        let mut reply = String::new();
        BufReader::new(&s).read_line(&mut reply)?;
        Ok(reply)
    })();
    match reply {
        Ok(reply) if !reply.trim().is_empty() => Response::json(200, reply.trim().to_string()),
        _ => Response::error(502, "zoned is not responding"),
    }
}
