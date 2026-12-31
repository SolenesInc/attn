use attn_protocol::{SavedPath, SessionID};
use attn_rt::gojson::{self, from_json, is_default, to_json};
use attn_rt::golang;

from_json! {
    /// What a store from before executions holds in place of an `Execution`.
    #[derive(Clone, PartialEq, serde::Serialize)]
    pub struct Dispatch {
        pub session_id: SessionID,
        pub crown: String,
        #[serde(skip_serializing_if = "is_default")]
        pub dispatcher_session: SessionID,
        #[serde(skip_serializing_if = "is_default")]
        pub dispatcher_member: String,
        #[serde(skip_serializing_if = "is_default")]
        pub cwd: SavedPath,
        #[serde(skip_serializing_if = "is_default")]
        pub agent: String,
        #[serde(skip_serializing_if = "is_default")]
        pub repository_root: SavedPath,
        #[serde(skip_serializing_if = "is_default")]
        pub repository_subdir: String,
        #[serde(skip_serializing_if = "is_default")]
        pub branch: String,
        #[serde(skip_serializing_if = "is_default")]
        pub captured_at: String,
        #[serde(skip_serializing_if = "is_default")]
        pub superseded_by: SessionID,
        #[serde(skip_serializing_if = "is_default")]
        pub operation_id: String,
        #[serde(skip_serializing_if = "is_default")]
        pub from_chief: bool,
    }
}
to_json!(Dispatch);

impl Dispatch {
    pub fn encode(&self) -> serde_json::Result<String> {
        golang::json(self)
    }
}

pub fn decode_dispatch(body: &[u8]) -> Result<Dispatch, String> {
    gojson::parse(body).map_err(|err| format!("this dispatch's stored body is not readable: {err}"))
}
