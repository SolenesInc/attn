use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use super::opt::zero_list;
use super::opt::{Raw, is_false, parse, present, present_raw, to_raw, zero};
use super::{Answer, Error, InboundRequest, State};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HooksState {
    #[serde(deserialize_with = "zero_list", skip_serializing_if = "Vec::is_empty")]
    pub callback_ids: Vec<String>,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub block: bool,
}

#[derive(Debug, Clone, Default)]
pub struct HookCallbackRequest {
    pub callback_id: String,
    pub hook_input: Option<Raw>,
    pub tool_use_id: Option<String>,
}

#[derive(Serialize)]
pub struct HookCall<'a> {
    #[serde(rename = "callbackId")]
    pub callback_id: &'a str,
    pub input: Option<&'a RawValue>,
    #[serde(rename = "toolUseID", skip_serializing_if = "Option::is_none")]
    pub tool_use_id: Option<&'a str>,
}

impl HookCallbackRequest {
    pub(super) fn input(&self) -> Raw {
        to_raw(&HookCall {
            callback_id: &self.callback_id,
            input: self.hook_input.as_deref(),
            tool_use_id: self.tool_use_id.as_deref(),
        })
    }

    pub(super) fn answer_alone(&self, s: &State) -> Option<Answer> {
        if s.d.hooks.callback_ids.contains(&self.callback_id) {
            return None;
        }
        let unknown = Error::UnknownHookCallback {
            callback_id: self.callback_id.clone(),
        };
        Some(Answer {
            error: unknown.to_string(),
            ..Answer::default()
        })
    }
}

pub(super) fn decode_hook_callback(_id: &str, request: &Raw) -> Result<InboundRequest, Error> {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Wire {
        #[serde(deserialize_with = "zero")]
        callback_id: String,
        #[serde(deserialize_with = "present_raw")]
        input: Option<Raw>,
        #[serde(deserialize_with = "present")]
        tool_use_id: Option<String>,
    }
    let r: Wire = parse(request.get())
        .map_err(|e| Error::Other(format!("claudesdk: a hook_callback request: {e}")))?;
    Ok(InboundRequest::HookCallback(HookCallbackRequest {
        callback_id: r.callback_id,
        hook_input: r.input,
        tool_use_id: r.tool_use_id,
    }))
}
