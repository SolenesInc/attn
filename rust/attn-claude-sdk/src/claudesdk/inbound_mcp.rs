use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use super::opt::zero_list;
use super::opt::{Raw, is_false, parse, present, present_raw, raw, to_raw, zero};
use super::{Answer, Error, InboundRequest, Options, State, init_mcp_servers};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct McpState {
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub sent_servers: bool,
    #[serde(deserialize_with = "zero_list", skip_serializing_if = "Vec::is_empty")]
    pub sdk_servers: Vec<String>,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub elicits: bool,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub dialogs: bool,
}

impl McpState {
    pub(super) fn new(o: &Options) -> McpState {
        McpState {
            sent_servers: init_mcp_servers(o).is_some(),
            elicits: o.on_elicitation.is_some(),
            dialogs: o.on_user_dialog.is_some(),
            sdk_servers: o
                .mcp_servers
                .iter()
                .flat_map(|servers| servers.iter())
                .filter(|(_, server)| server.in_process())
                .map(|(name, _)| name.clone())
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ElicitationControlRequest {
    #[serde(deserialize_with = "zero")]
    pub mcp_server_name: String,
    #[serde(deserialize_with = "zero")]
    pub message: String,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub elicitation_id: Option<String>,
    #[serde(
        deserialize_with = "present_raw",
        skip_serializing_if = "Option::is_none"
    )]
    pub requested_schema: Option<Raw>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub property_order: Option<Vec<String>>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip)]
    request_id: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ElicitationRequest<'a> {
    pub server_name: &'a str,
    pub message: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub elicitation_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requested_schema: Option<&'a RawValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<&'a str>,
}

pub const ELICITATION_DECLINE: &str = r#"{"action":"decline"}"#;

pub(super) fn decode_elicitation(id: &str, request: &Raw) -> Result<InboundRequest, Error> {
    let mut r: ElicitationControlRequest =
        parse(request.get()).map_err(|e| Error::Other(e.to_string()))?;
    r.request_id = id.to_string();
    Ok(InboundRequest::Elicitation(r))
}

impl ElicitationControlRequest {
    pub(super) fn answer_alone(&self, s: &State) -> Option<Answer> {
        (!s.d.mcp.elicits).then(|| Answer {
            result: raw(ELICITATION_DECLINE),
            ..Answer::default()
        })
    }

    pub(super) fn input(&self) -> Raw {
        callback_input(
            &self.request_id,
            &ElicitationRequest {
                server_name: &self.mcp_server_name,
                message: &self.message,
                mode: self.mode.as_deref(),
                url: self.url.as_deref(),
                elicitation_id: self.elicitation_id.as_deref(),
                requested_schema: self.requested_schema.as_deref(),
                title: self.title.as_deref(),
                display_name: self.display_name.as_deref(),
                description: self.description.as_deref(),
            },
        )
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct McpMessageRequest {
    #[serde(deserialize_with = "zero")]
    pub server_name: String,
    #[serde(deserialize_with = "present_raw")]
    pub message: Option<Raw>,
}

pub(super) fn decode_mcp_message(_id: &str, request: &Raw) -> Result<InboundRequest, Error> {
    let r = parse(request.get()).map_err(|e| Error::Other(e.to_string()))?;
    Ok(InboundRequest::McpMessage(r))
}

impl McpMessageRequest {
    pub(super) fn input(&self) -> Raw {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Args<'a> {
            server_name: &'a str,
            message: Option<&'a RawValue>,
        }
        to_raw(&Args {
            server_name: &self.server_name,
            message: self.message.as_deref(),
        })
    }

    pub(super) fn response(&self, answer: Option<&Raw>) -> Raw {
        #[derive(Serialize)]
        struct Response<'a> {
            mcp_response: Option<&'a Raw>,
        }
        to_raw(&Response {
            mcp_response: answer,
        })
    }

    pub(super) fn answer_alone(&self, s: &State) -> Option<Answer> {
        if s.d.mcp.sdk_servers.contains(&self.server_name) {
            return None;
        }
        Some(Answer {
            error: format!("SDK MCP server not found: {}", self.server_name),
            ..Answer::default()
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UserDialogControlRequest {
    #[serde(deserialize_with = "zero")]
    pub dialog_kind: String,
    #[serde(
        deserialize_with = "present_raw",
        skip_serializing_if = "Option::is_none"
    )]
    pub payload: Option<Raw>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub tool_use_id: Option<String>,
    #[serde(skip)]
    request_id: String,
}

#[derive(Serialize)]
pub struct UserDialogRequest<'a> {
    #[serde(rename = "dialogKind")]
    pub dialog_kind: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payload: Option<&'a RawValue>,
    #[serde(rename = "toolUseID", skip_serializing_if = "Option::is_none")]
    pub tool_use_id: Option<&'a str>,
}

pub(super) fn decode_request_user_dialog(id: &str, request: &Raw) -> Result<InboundRequest, Error> {
    let mut r: UserDialogControlRequest =
        parse(request.get()).map_err(|e| Error::Other(e.to_string()))?;
    r.request_id = id.to_string();
    Ok(InboundRequest::UserDialog(r))
}

impl UserDialogControlRequest {
    pub(super) fn answer_alone(&self, s: &State) -> Option<Answer> {
        (!s.d.mcp.dialogs).then(Answer::default)
    }

    pub(super) fn input(&self) -> Raw {
        callback_input(
            &self.request_id,
            &UserDialogRequest {
                dialog_kind: &self.dialog_kind,
                payload: self.payload.as_deref(),
                tool_use_id: self.tool_use_id.as_deref(),
            },
        )
    }
}

fn callback_input(request_id: &str, request: &impl Serialize) -> Raw {
    #[derive(Serialize)]
    struct CallbackOptions<'a> {
        #[serde(rename = "requestId")]
        request_id: &'a str,
    }
    #[derive(Serialize)]
    struct Args<'a, R> {
        request: &'a R,
        options: CallbackOptions<'a>,
    }
    to_raw(&Args {
        request,
        options: CallbackOptions { request_id },
    })
}
