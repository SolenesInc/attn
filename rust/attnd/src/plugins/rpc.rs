use std::collections::BTreeMap;
use std::time::{Duration, SystemTime};

use attn_harness::RawJson;
use attn_rt::golang::quote;
use attn_rt::{CancelCtx, gojson};
use parking_lot::Mutex;
use serde::Serialize;
use tokio::io::AsyncWrite;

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
