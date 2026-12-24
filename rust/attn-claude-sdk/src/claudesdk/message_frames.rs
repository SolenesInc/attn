use serde::{Deserialize, Serialize};

use super::opt::{Raw, present_raw, zero};
use super::{Effects, Message, State};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ControlRequestFrame {
    #[serde(deserialize_with = "zero")]
    pub request_id: String,
    #[serde(rename = "type", deserialize_with = "zero")]
    pub frame_type: String,
    #[serde(deserialize_with = "present_raw")]
    pub request: Option<Raw>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ControlResponseFrame {
    #[serde(rename = "type", deserialize_with = "zero")]
    pub frame_type: String,
    #[serde(deserialize_with = "present_raw")]
    pub response: Option<Raw>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ControlResponse {
    #[serde(deserialize_with = "zero")]
    pub subtype: String,
    #[serde(deserialize_with = "zero")]
    pub request_id: String,
    #[serde(
        deserialize_with = "present_raw",
        skip_serializing_if = "Option::is_none"
    )]
    pub response: Option<Raw>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ControlErrorResponse {
    #[serde(deserialize_with = "zero")]
    pub subtype: String,
    #[serde(deserialize_with = "zero")]
    pub request_id: String,
    #[serde(deserialize_with = "zero")]
    pub error: String,
    #[serde(
        rename = "error_code",
        deserialize_with = "zero",
        skip_serializing_if = "String::is_empty"
    )]
    pub code: String,
}

pub(super) fn on_control_request(s: &mut State, m: &Message, to: &mut dyn Effects) {
    s.inbound(m.raw.get(), to);
}

pub(super) fn on_control_response(s: &mut State, m: &Message, to: &mut dyn Effects) {
    s.match_response(m, to);
}
