//! Talks to zoned over its socket on a background thread, so a slow reply
//! never freezes the screen. Polls status every second, and sends commands
//! as soon as they're asked for.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

use serde_json::Value;
use zoned::protocol::{Request, SOCKET};

const POLL: Duration = Duration::from_secs(1);
const TIMEOUT: Duration = Duration::from_secs(3);

pub enum Reply {
    /// zoned's status (every reply that succeeds includes it).
    Status(Value),
    /// zoned answered, but refused the request.
    Refused(String),
    /// zoned couldn't be reached.
    Offline(String),
}

fn call(req: &Request) -> Reply {
    let result = (|| -> std::io::Result<String> {
        let mut stream = UnixStream::connect(SOCKET)?;
        stream.set_read_timeout(Some(TIMEOUT))?;
        stream.set_write_timeout(Some(TIMEOUT))?;
        writeln!(stream, "{}", serde_json::to_string(req).expect("request serializes"))?;
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line)?;
        Ok(line)
    })();
    let line = match result {
        Ok(line) => line,
        Err(e) => return Reply::Offline(e.to_string()),
    };
    match serde_json::from_str::<Value>(&line) {
        Ok(v) if v["ok"] == true => Reply::Status(v),
        Ok(v) => Reply::Refused(v["error"].as_str().unwrap_or("refused").to_string()),
        Err(e) => Reply::Offline(format!("bad reply: {e}")),
    }
}

/// Start the client thread. Replies go to `on_reply`; it returns false to stop.
pub fn spawn(mut on_reply: impl FnMut(Reply) -> bool + Send + 'static) -> Sender<Request> {
    let (tx, rx) = mpsc::channel::<Request>();
    thread::spawn(move || loop {
        let req = match rx.recv_timeout(POLL) {
            Ok(req) => req,
            Err(RecvTimeoutError::Timeout) => Request::Status,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        if !on_reply(call(&req)) {
            return;
        }
    });
    tx
}
