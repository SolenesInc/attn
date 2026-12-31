use std::time::Duration;

use attn_rt::gojson::is_default;
use attn_rt::golang::zero_if_null;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

pub const RPC_MAJOR: i32 = 1;
pub const RPC_MINOR: i32 = 1;

pub const MIN_COMPATIBLE_RPC_MINOR: i32 = 0;

pub const TEARDOWN_RPC_TIMEOUT: Duration = Duration::from_secs(15);

pub const METHOD_HELLO: &str = "hello";
pub const METHOD_INFO: &str = "info";
pub const METHOD_SCREEN_SNAPSHOT: &str = "snapshot";
pub const METHOD_READ_TEXT: &str = "read_text";
pub const METHOD_WAIT_BLOCK: &str = "wait_block";
pub const METHOD_ATTACH: &str = "attach";
pub const METHOD_WATCH: &str = "watch";
pub const METHOD_DETACH: &str = "detach";
pub const METHOD_INPUT: &str = "input";
pub const METHOD_RESIZE: &str = "resize";
pub const METHOD_SET_THEME: &str = "set_theme";
pub const METHOD_SIGNAL: &str = "signal";
pub const METHOD_REMOVE: &str = "remove";
pub const METHOD_HEALTH: &str = "health";
pub const METHOD_KITTY_IMAGE: &str = "kitty_image";

pub const EVENT_OUTPUT: &str = "output";
pub const EVENT_DESYNC: &str = "desync";
pub const EVENT_TITLE_CHANGED: &str = "title_changed";
pub const EVENT_STATE_CHANGED: &str = "state_changed";
pub const EVENT_EXIT: &str = "exit";
pub const EVENT_TEARDOWN_ESCALATED: &str = "teardown_escalated";
pub const EVENT_RESIZE: &str = "resize";
pub const EVENT_KITTY_PLACEMENTS: &str = "kitty_placements";

pub const ERR_BAD_REQUEST: &str = "bad_request";
pub const ERR_UNSUPPORTED_VERSION: &str = "unsupported_version";
pub const ERR_UNAUTHORIZED: &str = "unauthorized";
pub const ERR_SESSION_NOT_FOUND: &str = "session_not_found";
pub const ERR_SESSION_NOT_RUNNING: &str = "session_not_running";
pub const ERR_IO: &str = "io_error";
pub const ERR_INPUT_QUEUE_FULL: &str = "input_queue_full";
pub const ERR_INTERNAL: &str = "internal_error";
pub const ERR_IMAGE_NOT_FOUND: &str = "image_not_found";
pub const ERR_SHUTTING_DOWN: &str = "shutting_down";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RpcError {
    pub code: String,
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct RequestEnvelope<P> {
    #[serde(rename = "type")]
    pub kind: String,
    pub id: String,
    pub method: String,
    #[serde(skip_serializing_if = "is_default")]
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<P>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ResponseEnvelope {
    #[serde(rename = "type")]
    pub kind: String,
    pub id: String,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Box<RawValue>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EventEnvelope {
    #[serde(rename = "type")]
    pub kind: String,
    pub event: String,
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seq: Option<u32>,
    #[serde(with = "base64_bytes", skip_serializing_if = "Vec::is_empty")]
    pub data: Vec<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cols: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rows: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub xpixel: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ypixel: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_signal: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state_source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state_detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state_observed_at: Option<String>,
    #[serde(
        deserialize_with = "zero_if_null",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub placements: Vec<KittyPlacement>,
    #[serde(skip_serializing_if = "is_default")]
    pub lifecycle_id: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KittyPlacement {
    pub image_id: u32,
    pub placement_id: u32,
    #[serde(skip_serializing_if = "is_default")]
    pub r#virtual: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub z: i32,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub grid_cols: u32,
    pub grid_rows: u32,
    pub viewport_col: i32,
    pub viewport_row: i32,
    #[serde(skip_serializing_if = "is_default")]
    pub viewport_visible: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub source_x: u32,
    #[serde(skip_serializing_if = "is_default")]
    pub source_y: u32,
    #[serde(skip_serializing_if = "is_default")]
    pub source_width: u32,
    #[serde(skip_serializing_if = "is_default")]
    pub source_height: u32,
    pub image_generation: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HelloParams {
    pub rpc_major: i32,
    pub rpc_minor: i32,
    pub daemon_instance_id: String,
    pub control_token: String,
    #[serde(skip_serializing_if = "is_default")]
    pub session_id: String,
    #[serde(skip_serializing_if = "is_default")]
    pub snapshot_format: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HelloResult {
    pub worker_version: String,
    pub rpc_major: i32,
    pub rpc_minor: i32,
    pub daemon_instance_id: String,
    pub session_id: String,
    #[serde(skip_serializing_if = "is_default")]
    pub snapshot_format: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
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
    #[serde(skip_serializing_if = "is_default")]
    pub last_signal_claim: String,
    #[serde(skip_serializing_if = "is_default")]
    pub last_signal_detail: String,
    #[serde(skip_serializing_if = "is_default")]
    pub last_signal_source: String,
    #[serde(skip_serializing_if = "is_default")]
    pub last_signal_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_signal: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AttachResult {
    pub last_seq: u32,
    pub cols: u16,
    pub rows: u16,
    pub pid: i32,
    pub running: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_signal: Option<String>,
    #[serde(with = "base64_bytes", skip_serializing_if = "Vec::is_empty")]
    pub ghostty_snapshot: Vec<u8>,
    #[serde(skip_serializing_if = "is_default")]
    pub ghostty_snapshot_format: String,
    #[serde(
        deserialize_with = "zero_if_null",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub ghostty_blocks: Vec<AttachBlock>,
    #[serde(
        deserialize_with = "zero_if_null",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub ghostty_placements: Vec<KittyPlacement>,
    #[serde(skip_serializing_if = "is_default")]
    pub ghostty_scrollback_truncated: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScreenSnapshotResult {
    pub last_seq: u32,
    pub cols: u16,
    pub rows: u16,
    pub running: bool,
    #[serde(with = "base64_bytes", skip_serializing_if = "Vec::is_empty")]
    pub screen_snapshot: Vec<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screen_text: Option<String>,
    #[serde(skip_serializing_if = "is_default")]
    pub screen_cols: u16,
    #[serde(skip_serializing_if = "is_default")]
    pub screen_rows: u16,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AttachBlock {
    pub id: u64,
    #[serde(skip_serializing_if = "is_default")]
    pub pending: bool,
    pub prompt_row: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_row: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_col: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_start_row: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_row: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_start_col: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_col: Option<i32>,
    #[serde(skip_serializing_if = "is_default")]
    pub end_inclusive: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AttachParams {
    #[serde(skip_serializing_if = "is_default")]
    pub subscriber_id: String,
    #[serde(skip_serializing_if = "is_default")]
    pub omit_replay: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InputParams {
    pub data: String,
    #[serde(skip_serializing_if = "is_default")]
    pub place_within_ms: i64,
    /// A view answered the program's query. A host that answers every query itself drops the input,
    /// and an older host, which leaves some of them to the views, does not know the field and
    /// writes it.
    #[serde(skip_serializing_if = "is_default")]
    pub view_reply: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResizeParams {
    pub cols: u16,
    pub rows: u16,
    #[serde(skip_serializing_if = "is_default")]
    pub xpixel: u16,
    #[serde(skip_serializing_if = "is_default")]
    pub ypixel: u16,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResizeResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream_ordered: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SignalParams {
    pub signal: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SetThemeParams {
    pub foreground: String,
    pub background: String,
    pub cursor: String,
    pub ansi_palette: [String; 16],
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KittyImageParams {
    pub image_id: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KittyImageResult {
    pub image_id: u32,
    pub width: u32,
    pub height: u32,
    pub format: String,
    pub generation: u64,
    pub data: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReadTextParams {
    pub mode: String,
    #[serde(skip_serializing_if = "is_default")]
    pub lines: i64,
}

/// Go's JSON of bytes.
mod base64_bytes {
    use std::borrow::Cow;

    use base64::Engine;
    use base64::alphabet::STANDARD;
    use base64::engine::{GeneralPurpose, GeneralPurposeConfig};
    use serde::de::Error;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    const GO: GeneralPurpose = GeneralPurpose::new(
        &STANDARD,
        GeneralPurposeConfig::new().with_decode_allow_trailing_bits(true),
    );

    pub fn serialize<S: Serializer>(bytes: &[u8], to: S) -> Result<S::Ok, S::Error> {
        GO.encode(bytes).serialize(to)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<u8>, D::Error> {
        #[derive(Deserialize)]
        struct Text<'a>(#[serde(borrow)] Cow<'a, str>);
        match Option::<Text>::deserialize(from)? {
            None => Ok(Vec::new()),
            Some(Text(text)) => GO.decode(text.as_bytes()).map_err(D::Error::custom),
        }
    }
}
