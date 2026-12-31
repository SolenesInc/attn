use std::collections::BTreeMap;

use attn_harness::RawJson;
use attn_protocol::{HarnessModel, TerminalID};
use attn_rt::gojson::{self, is_default};
use serde::Serialize;

#[derive(Clone, Serialize)]
pub(super) struct LaunchInstructions {
    pub(super) kind: &'static str,
    pub(super) content: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) profile_id: String,
}

#[derive(Clone, Default, Serialize)]
pub(super) struct SpawnParams {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) executable: String,
    pub(super) agent: String,
    #[serde(rename = "session_id")]
    pub(super) terminal: TerminalID,
    pub(super) run_id: String,
    pub(super) cwd: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) label: String,
    #[serde(skip_serializing_if = "is_default")]
    pub(super) yolo: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) model: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) effort: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) initial_prompt: String,
    #[serde(skip_serializing_if = "RawJson::is_empty")]
    pub(super) metadata: RawJson,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) resume_session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) instructions: Option<LaunchInstructions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) agent_tools: Option<OfferedTools>,
}

#[derive(Clone, Serialize)]
pub(super) struct OfferedTools {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) url: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) credential: String,
    pub(super) description: String,
}

#[derive(Clone, PartialEq, Eq, Hash, Serialize)]
pub(super) struct ResumeConversation {
    pub(super) agent: String,
    pub(super) cwd: String,
    pub(super) resume_session_id: String,
}

#[derive(Serialize)]
pub(super) struct ResumeAvailableParams<'a> {
    pub(super) conversations: &'a [ResumeConversation],
}

#[derive(Serialize)]
pub(super) struct SessionClosedParams {
    #[serde(rename = "session_id")]
    pub(super) terminal: TerminalID,
    pub(super) run_id: String,
    pub(super) reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) exit_code: Option<i32>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) signal: String,
}

#[derive(Default, Serialize)]
pub(super) struct DeliverParams {
    #[serde(rename = "session_id")]
    pub(super) terminal: TerminalID,
    pub(super) run_id: String,
    pub(super) input_id: String,
    pub(super) text: String,
    #[serde(skip_serializing_if = "str::is_empty")]
    pub(super) voice: &'static str,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) conversation_id: String,
}

gojson::from_json! {
    pub(super) struct SpawnResult {
        pub(super) argv: Vec<Option<String>>,
        pub(super) env: BTreeMap<String, Option<String>>,
        pub(super) cwd: String,
    }

    pub(super) struct ResumeAvailableResult {
        pub(super) availability: Vec<ResumeAnswer>,
    }

    pub(super) struct ResumeAnswer {
        pub(super) agent: String,
        pub(super) cwd: String,
        pub(super) resume_session_id: String,
        pub(super) available: bool,
        pub(super) reason: String,
    }

    pub(super) struct SessionClosedResult {
        pub(super) ok: bool,
    }

    pub(super) struct DeliverResult {
        pub(super) ok: bool,
        pub(super) status: String,
        pub(super) reason: String,
    }

    pub(super) struct ReportedModels {
        pub(super) models: Vec<Option<HarnessModel>>,
        pub(super) detail: String,
    }
}
