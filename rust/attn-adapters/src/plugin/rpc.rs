use std::collections::BTreeMap;
use std::time::{Duration, SystemTime};

use attn_harness::RawJson;
use attn_rt::golang::quote;
use attn_rt::{CancelCtx, gojson};
use parking_lot::Mutex;
use serde::Serialize;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader};

use super::jsonrpc_peer::{CallError, Message, Peer};

pub const API_VERSION: i64 = 7;
pub const DRIVER_CALL_TIMEOUT: Duration = Duration::from_secs(30);

gojson::from_json! {
    pub struct Hello {
        pub name: String,
        pub version: String,
        pub attn_api_version: i64,
        pub generation: u64,
        pub surfaces: Vec<String>,
        pub surface_timeouts_ms: BTreeMap<String, Option<i64>>,
    }
}

/// What the first frame of a connection is.
pub enum FirstFrame {
    Command,
    Hello { id: RawJson, hello: Hello },
    Refused { id: RawJson, why: String },
}

pub fn first_frame(frame: &[u8]) -> FirstFrame {
    let Some(message) = gojson::read::<Message>(frame) else {
        return FirstFrame::Command;
    };
    if message.jsonrpc.is_empty() && message.method.is_empty() {
        return FirstFrame::Command;
    }
    match read_hello(&message) {
        Ok(hello) => FirstFrame::Hello {
            id: message.id,
            hello,
        },
        Err(why) => FirstFrame::Refused {
            id: message.id,
            why,
        },
    }
}

fn read_hello(message: &Message) -> Result<Hello, String> {
    if message.jsonrpc != "2.0" {
        return Err("jsonrpc must be \"2.0\"".into());
    }
    if message.method != "hello" {
        return Err(format!(
            "first plugin method must be hello, got {}",
            quote(&message.method)
        ));
    }
    if message.id_key().is_empty() {
        return Err("hello requires an id".into());
    }
    let hello: Hello = gojson::parse(message.params.text().as_bytes())
        .map_err(|err| format!("decode hello params: {err}"))?;
    if hello.name.trim().is_empty() {
        return Err("hello params.name is required".into());
    }
    if hello.attn_api_version != API_VERSION {
        return Err(format!(
            "unsupported attn_api_version {}",
            hello.attn_api_version
        ));
    }
    if hello.generation == 0 {
        return Err("hello params.generation is required".into());
    }
    Ok(hello)
}

#[derive(Clone, Debug)]
pub struct ReportedHealth {
    pub status: String,
    pub message: String,
    /// None until the first check.
    pub checked_at: Option<SystemTime>,
}

pub struct Connection {
    pub name: String,
    pub generation: u64,
    pub peer: Peer,
    health: Mutex<ReportedHealth>,
}

impl Connection {
    pub fn new(hello: &Hello, writer: impl AsyncWrite + Send + Unpin + 'static) -> Connection {
        let name = hello.name.trim();
        Connection {
            name: name.into(),
            generation: hello.generation,
            peer: Peer::new(format!("plugin {}", quote(name)), writer),
            health: Mutex::new(ReportedHealth {
                status: "unknown".into(),
                message: String::new(),
                checked_at: None,
            }),
        }
    }

    /// An answer that does not get through has closed the connection, which its reader sees.
    pub async fn send(&self, message: &Message) {
        let (ctx, _within_the_limit) = CancelCtx::background().with_timeout(DRIVER_CALL_TIMEOUT);
        let _ = self.peer.send(&ctx, message).await;
    }

    pub async fn request(
        &self,
        ctx: &CancelCtx,
        method: &str,
        params: &(impl Serialize + Sync),
    ) -> Result<RawJson, CallError> {
        self.peer.request(ctx, method, params).await
    }

    /// Says whether the health is another one now.
    pub fn set_health(&self, status: &str, message: &str, at: SystemTime) -> bool {
        let message = message.trim();
        let mut health = self.health.lock();
        let changed = health.status != status || health.message != message;
        *health = ReportedHealth {
            status: status.into(),
            message: message.into(),
            checked_at: Some(at),
        };
        changed
    }

    pub fn health(&self) -> ReportedHealth {
        self.health.lock().clone()
    }
}

/// One message a line, without its white space. None at the end of the connection. When a write finds that end, the lines
/// that were read already still come: a plugin may report and leave without waiting for the answers.
pub async fn read_frame(
    reader: &mut BufReader<impl AsyncRead + Unpin>,
    plugin: &Connection,
) -> Option<Vec<u8>> {
    loop {
        let mut line = Vec::new();
        let read = tokio::select! {
            biased;
            () = plugin.peer.hung_up().cancelled(), if !reader.buffer().contains(&b'\n') => return None,
            read = reader.read_until(b'\n', &mut line) => read,
        };
        let frame = line.trim_ascii();
        if !frame.is_empty() {
            return Some(frame.to_vec());
        }
        if !matches!(read, Ok(1..)) {
            return None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn what_a_plugin_reported_before_it_left_is_read_after_an_answer_to_it_fails() {
        let (daemon, plugin) = tokio::io::duplex(1024);
        let hello = Hello {
            name: "leaver".into(),
            ..Hello::default()
        };
        let connection = Connection::new(&hello, daemon);
        drop(plugin);
        let mut reader = BufReader::new(&b"{\"id\":1}\n{\"id\":2}\nhalf"[..]);
        let first = read_frame(&mut reader, &connection).await;
        assert_eq!(first.as_deref(), Some(&b"{\"id\":1}"[..]));
        let answered = Message::result(&RawJson::new("1"), &serde_json::json!({}));
        connection.send(&answered).await;
        assert!(connection.peer.hung_up().is_cancelled());
        let second = read_frame(&mut reader, &connection).await;
        assert_eq!(second.as_deref(), Some(&b"{\"id\":2}"[..]));
        assert_eq!(read_frame(&mut reader, &connection).await, None);
    }
}
