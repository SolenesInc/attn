use serde::{Deserialize, Serialize};
use serde_json::Value;
use serde_json::value::RawValue;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};

use crate::pty::Error;

pub const RPC_MAJOR: i64 = 1;
pub const RPC_MINOR: i64 = 1;

pub mod b64 {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use serde::Deserializer;
    use serde::de::{Error, Visitor};

    pub fn encode(data: &[u8]) -> String {
        STANDARD.encode(data)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(source: D) -> Result<Option<Vec<u8>>, D::Error> {
        struct Decoded;
        impl<'de> Visitor<'de> for Decoded {
            type Value = Option<Vec<u8>>;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("base64 bytes")
            }
            fn visit_unit<E: Error>(self) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_str<E: Error>(self, text: &str) -> Result<Self::Value, E> {
                STANDARD.decode(text).map(Some).map_err(E::custom)
            }
        }
        source.deserialize_any(Decoded)
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RpcError {
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub message: String,
}

#[derive(Serialize)]
struct RequestEnvelope<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    id: &'a str,
    method: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    session_id: &'a str,
    params: &'a Value,
}

pub type EventEnvelope = Frame;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Frame {
    #[serde(rename = "type")]
    pub kind: String,
    pub id: String,
    pub ok: bool,
    pub result: Option<Box<RawValue>>,
    pub error: Option<RpcError>,
    pub event: String,
    pub session_id: String,
    pub seq: Option<u32>,
    #[serde(deserialize_with = "b64::deserialize")]
    pub data: Option<Vec<u8>>,
    pub reason: Option<String>,
    pub cols: Option<u16>,
    pub rows: Option<u16>,
    pub xpixel: Option<u16>,
    pub ypixel: Option<u16>,
    pub title: Option<String>,
    pub state: Option<String>,
    pub exit_code: Option<i64>,
    pub exit_signal: Option<String>,
    pub state_source: Option<String>,
    pub state_observed_at: Option<String>,
    pub placements: Vec<KittyPlacement>,
    pub lifecycle_id: String,
}

fn zero<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KittyPlacement {
    pub image_id: u32,
    pub placement_id: u32,
    #[serde(skip_serializing_if = "zero")]
    pub r#virtual: bool,
    #[serde(skip_serializing_if = "zero")]
    pub z: i32,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub grid_cols: u32,
    pub grid_rows: u32,
    pub viewport_col: i32,
    pub viewport_row: i32,
    #[serde(skip_serializing_if = "zero")]
    pub viewport_visible: bool,
    #[serde(skip_serializing_if = "zero")]
    pub source_x: u32,
    #[serde(skip_serializing_if = "zero")]
    pub source_y: u32,
    #[serde(skip_serializing_if = "zero")]
    pub source_width: u32,
    #[serde(skip_serializing_if = "zero")]
    pub source_height: u32,
    pub image_generation: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct HelloResult {
    pub rpc_major: i64,
    pub rpc_minor: i64,
    pub daemon_instance_id: String,
    pub session_id: String,
    pub snapshot_format: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct InfoResult {
    pub title: String,
    pub running: bool,
    pub agent: String,
    pub cwd: String,
    pub cols: u16,
    pub rows: u16,
    pub worker_pid: i32,
    pub child_pid: i32,
    pub last_seq: u32,
    pub state: String,
    pub last_signal_claim: String,
    pub last_signal_source: String,
    pub last_signal_at: String,
    pub exit_code: Option<i64>,
    pub exit_signal: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct AttachResult {
    pub last_seq: u32,
    pub cols: u16,
    pub rows: u16,
    pub pid: i64,
    pub running: bool,
    pub exit_code: Option<i64>,
    pub exit_signal: Option<String>,
    pub ghostty_snapshot: String,
    pub ghostty_snapshot_format: String,
    pub ghostty_blocks: Vec<AttachBlock>,
    pub ghostty_placements: Vec<KittyPlacement>,
    pub ghostty_scrollback_truncated: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct AttachBlock {
    pub id: u64,
    pub pending: bool,
    pub prompt_row: i32,
    pub input_row: Option<i32>,
    pub input_col: Option<i32>,
    pub output_start_row: Option<i32>,
    pub end_row: Option<i32>,
    pub output_start_col: Option<i32>,
    pub end_col: Option<i32>,
    pub end_inclusive: bool,
    pub command: Option<String>,
    pub exit_code: Option<i32>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ScreenSnapshotResult {
    pub last_seq: u32,
    pub cols: u16,
    pub rows: u16,
    pub running: bool,
    pub screen_snapshot: String,
    pub screen_text: Option<String>,
    pub screen_cols: u16,
    pub screen_rows: u16,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ResizeResult {
    pub stream_ordered: Option<bool>,
}

pub struct FrameReader {
    source: BufReader<OwnedReadHalf>,
    line: Vec<u8>,
}

impl FrameReader {
    pub fn new(source: OwnedReadHalf) -> FrameReader {
        FrameReader {
            source: BufReader::with_capacity(64 * 1024, source),
            line: Vec::new(),
        }
    }

    /// Cancel-safe: a dropped read leaves the bytes it had in `line`, and the next call goes on from them.
    pub async fn next(&mut self) -> Result<Frame, Error> {
        self.source.read_until(b'\n', &mut self.line).await?;
        if self.line.last() != Some(&b'\n') {
            return Err(Error::Io(
                std::io::ErrorKind::UnexpectedEof,
                "EOF".to_string(),
            ));
        }
        let frame: Result<Frame, _> = serde_json::from_slice(&self.line);
        self.line.clear();
        let frame = frame.map_err(|err| Error::other(err.to_string()))?;
        match frame.kind.as_str() {
            "res" | "evt" => Ok(frame),
            _ => Err(Error::other("unknown frame type")),
        }
    }

    pub async fn response(&mut self, id: &str) -> Result<Frame, Error> {
        loop {
            let frame = self.next().await?;
            if frame.kind == "res" && frame.id == id {
                return Ok(frame);
            }
        }
    }
}

pub struct FrameWriter(OwnedWriteHalf);

impl FrameWriter {
    pub fn new(sink: OwnedWriteHalf) -> FrameWriter {
        FrameWriter(sink)
    }

    pub async fn request(
        &mut self,
        id: &str,
        method: &str,
        session_id: &str,
        params: &Value,
    ) -> Result<(), Error> {
        let mut line = serde_json::to_vec(&RequestEnvelope {
            kind: "req",
            id,
            method,
            session_id,
            params,
        })
        .map_err(|err| Error::other(err.to_string()))?;
        line.push(b'\n');
        self.0.write_all(&line).await?;
        Ok(())
    }
}

pub struct HostConn {
    pub reader: FrameReader,
    pub writer: FrameWriter,
}
