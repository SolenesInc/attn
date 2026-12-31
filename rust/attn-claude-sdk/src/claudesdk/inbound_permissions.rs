use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};

use super::opt::{Null, nullable_list};
use super::opt::{Obj, Raw, Record, parse, present, present_raw, to_raw, zero};
use super::{Error, InboundRequest};

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PermissionsState {}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkOutside {
    pub path: String,
    pub landing: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputerFolder {
    pub path: String,
    pub computer_name: String,
}

fn exact_opt<'de, D: Deserializer<'de>, T: DeserializeOwned>(d: D) -> Result<Option<T>, D::Error> {
    let raw = Raw::deserialize(d)?;
    Ok(serde_json::from_str::<T>(raw.get()).ok())
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolPermissionOptions {
    #[serde(
        deserialize_with = "nullable_list",
        skip_serializing_if = "Null::is_absent"
    )]
    pub suggestions: Null<Vec<PermissionUpdate>>,
    #[serde(rename = "blockedPath", skip_serializing_if = "Option::is_none")]
    pub blocked_path: Option<String>,
    #[serde(
        rename = "mcpServer",
        deserialize_with = "present_raw",
        skip_serializing_if = "Option::is_none"
    )]
    pub mcp_server: Option<Raw>,
    #[serde(rename = "decisionReason", skip_serializing_if = "Option::is_none")]
    pub decision_reason: Option<String>,
    #[serde(rename = "decisionReasonType", skip_serializing_if = "Option::is_none")]
    pub decision_reason_type: Option<String>,
    #[serde(rename = "decisionReasonCode", skip_serializing_if = "Option::is_none")]
    pub decision_reason_code: Option<String>,
    #[serde(
        rename = "serverPolicyAskOnly",
        skip_serializing_if = "Option::is_none"
    )]
    pub server_policy_ask_only: Option<bool>,
    #[serde(rename = "planFloorAskOnly", skip_serializing_if = "Option::is_none")]
    pub plan_floor_ask_only: Option<bool>,
    #[serde(rename = "checkedCallAskOnly", skip_serializing_if = "Option::is_none")]
    pub checked_call_ask_only: Option<bool>,
    #[serde(rename = "askOnlyFalseCause", skip_serializing_if = "Option::is_none")]
    pub ask_only_false_cause: Option<String>,
    #[serde(rename = "turnInOwnWords", skip_serializing_if = "Option::is_none")]
    pub turn_in_own_words: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(rename = "displayName", skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(rename = "defaultToNo", skip_serializing_if = "Option::is_none")]
    pub default_to_no: Option<bool>,
    #[serde(rename = "nonBlocking", skip_serializing_if = "Option::is_none")]
    pub non_blocking: Option<bool>,
    #[serde(rename = "promptQuestion", skip_serializing_if = "Option::is_none")]
    pub prompt_question: Option<String>,
    #[serde(rename = "promptDetail", skip_serializing_if = "Option::is_none")]
    pub prompt_detail: Option<String>,
    #[serde(rename = "autoModeUnchecked", skip_serializing_if = "Option::is_none")]
    pub auto_mode_unchecked: Option<bool>,
    #[serde(
        rename = "suppressAlwaysAllowRule",
        skip_serializing_if = "Option::is_none"
    )]
    pub suppress_always_allow_rule: Option<bool>,
    #[serde(rename = "managedRulesOnly", skip_serializing_if = "Option::is_none")]
    pub managed_rules_only: Option<bool>,
    #[serde(rename = "noSandbox", skip_serializing_if = "Option::is_none")]
    pub no_sandbox: Option<bool>,
    #[serde(rename = "protectedFile", skip_serializing_if = "Option::is_none")]
    pub protected_file: Option<String>,
    #[serde(rename = "linkOutside", skip_serializing_if = "Option::is_none")]
    pub link_outside: Option<LinkOutside>,
    #[serde(rename = "commandReason", skip_serializing_if = "Option::is_none")]
    pub command_reason: Option<String>,
    #[serde(rename = "askRuleSource", skip_serializing_if = "Option::is_none")]
    pub ask_rule_source: Option<String>,
    #[serde(rename = "toolWarning", skip_serializing_if = "Option::is_none")]
    pub tool_warning: Option<String>,
    #[serde(rename = "toolUseID", deserialize_with = "zero")]
    pub tool_use_id: String,
    #[serde(rename = "agentID", skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plugin: Option<String>,
    #[serde(rename = "requestId", deserialize_with = "zero")]
    pub request_id: String,
    #[serde(
        rename = "requiresUserInteraction",
        skip_serializing_if = "Option::is_none"
    )]
    pub requires_user_interaction: Option<bool>,
    #[serde(rename = "serverPrompt", skip_serializing_if = "Option::is_none")]
    pub server_prompt: Option<String>,
    #[serde(rename = "computerFolder", skip_serializing_if = "Option::is_none")]
    pub computer_folder: Option<ComputerFolder>,
    #[serde(rename = "matchedAskRule", skip_serializing_if = "Option::is_none")]
    pub matched_ask_rule: Option<MatchedAskRule>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MatchedAskRule {
    #[serde(deserialize_with = "zero")]
    pub source: String,
    #[serde(rename = "toolName", deserialize_with = "zero")]
    pub tool_name: String,
    #[serde(rename = "ruleContent", skip_serializing_if = "Option::is_none")]
    pub rule_content: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct CanUseToolRequest {
    pub tool_name: String,
    pub tool_input: Option<Raw>,
    pub options: ToolPermissionOptions,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct CanUseToolWire {
    #[serde(deserialize_with = "zero")]
    tool_name: String,
    #[serde(deserialize_with = "present_raw")]
    mcp_server: Option<Raw>,
    #[serde(deserialize_with = "present_raw")]
    input: Option<Raw>,
    #[serde(deserialize_with = "nullable_list")]
    permission_suggestions: Null<Vec<PermissionUpdate>>,
    #[serde(deserialize_with = "present")]
    blocked_path: Option<String>,
    #[serde(deserialize_with = "present")]
    decision_reason: Option<String>,
    #[serde(deserialize_with = "exact_opt")]
    decision_reason_type: Option<String>,
    #[serde(deserialize_with = "exact_opt")]
    decision_reason_code: Option<String>,
    #[serde(deserialize_with = "present")]
    suppress_always_allow_rule: Option<bool>,
    #[serde(deserialize_with = "exact_opt")]
    server_policy_ask_only: Option<bool>,
    #[serde(deserialize_with = "exact_opt")]
    plan_floor_ask_only: Option<bool>,
    #[serde(deserialize_with = "exact_opt")]
    checked_call_ask_only: Option<bool>,
    #[serde(deserialize_with = "exact_opt")]
    ask_only_false_cause: Option<String>,
    #[serde(deserialize_with = "exact_opt")]
    turn_in_own_words: Option<bool>,
    #[serde(deserialize_with = "present")]
    default_to_no: Option<bool>,
    #[serde(deserialize_with = "exact_opt")]
    non_blocking: Option<bool>,
    #[serde(deserialize_with = "exact_opt")]
    prompt_question: Option<String>,
    #[serde(deserialize_with = "exact_opt")]
    prompt_detail: Option<String>,
    #[serde(deserialize_with = "exact_opt")]
    auto_mode_unchecked: Option<bool>,
    #[serde(deserialize_with = "exact_opt")]
    managed_rules_only: Option<bool>,
    #[serde(deserialize_with = "exact_opt")]
    no_sandbox: Option<bool>,
    #[serde(deserialize_with = "exact_opt")]
    protected_file: Option<String>,
    #[serde(deserialize_with = "present_raw")]
    link_outside: Option<Raw>,
    #[serde(deserialize_with = "exact_opt")]
    command_reason: Option<String>,
    #[serde(deserialize_with = "exact_opt")]
    ask_rule_source: Option<String>,
    #[serde(deserialize_with = "exact_opt")]
    tool_warning: Option<String>,
    #[serde(deserialize_with = "exact_opt")]
    requires_user_interaction: Option<bool>,
    #[serde(deserialize_with = "exact_opt")]
    plugin: Option<String>,
    #[serde(deserialize_with = "exact_opt")]
    server_prompt: Option<String>,
    #[serde(deserialize_with = "present_raw")]
    computer_folder: Option<Raw>,
    #[serde(deserialize_with = "present")]
    matched_ask_rule: Option<MatchedAskRuleWire>,
    #[serde(deserialize_with = "present")]
    title: Option<String>,
    #[serde(deserialize_with = "present")]
    display_name: Option<String>,
    #[serde(deserialize_with = "zero")]
    tool_use_id: String,
    #[serde(deserialize_with = "present")]
    agent_id: Option<String>,
    #[serde(deserialize_with = "present")]
    description: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct MatchedAskRuleWire {
    #[serde(deserialize_with = "zero")]
    source: String,
    #[serde(deserialize_with = "zero")]
    tool_name: String,
    #[serde(deserialize_with = "present")]
    rule_content: Option<String>,
}

fn exact_string(obj: &Obj, key: &str) -> Option<String> {
    let raw = obj.raw(key)?;
    serde_json::from_str::<String>(raw.get()).ok()
}

fn decode_link_outside(raw: Option<Raw>) -> Option<LinkOutside> {
    let obj = Obj::read(raw?.get())?;
    Some(LinkOutside {
        path: exact_string(&obj, "path")?,
        landing: exact_string(&obj, "landing")?,
    })
}

fn decode_computer_folder(raw: Option<Raw>) -> Option<ComputerFolder> {
    let obj = Obj::read(raw?.get())?;
    Some(ComputerFolder {
        path: exact_string(&obj, "path")?,
        computer_name: exact_string(&obj, "computer_name")?,
    })
}

pub(super) fn decode_can_use_tool(id: &str, request: &Raw) -> Result<InboundRequest, Error> {
    let w: CanUseToolWire = parse(request.get())
        .map_err(|e| Error::Other(format!("claudesdk: a can_use_tool request: {e}")))?;
    let turn_in_own_words = (w.server_policy_ask_only == Some(true)
        && w.turn_in_own_words == Some(true))
    .then_some(true);
    let options = ToolPermissionOptions {
        suggestions: w.permission_suggestions,
        blocked_path: w.blocked_path,
        mcp_server: w.mcp_server,
        decision_reason: w.decision_reason,
        decision_reason_type: w.decision_reason_type,
        decision_reason_code: w.decision_reason_code,
        server_policy_ask_only: w.server_policy_ask_only,
        plan_floor_ask_only: w.plan_floor_ask_only,
        checked_call_ask_only: w.checked_call_ask_only,
        ask_only_false_cause: w.ask_only_false_cause,
        turn_in_own_words,
        title: w.title,
        display_name: w.display_name,
        description: w.description,
        default_to_no: w.default_to_no,
        non_blocking: w.non_blocking.filter(|&v| v),
        prompt_question: w.prompt_question,
        prompt_detail: w.prompt_detail,
        auto_mode_unchecked: w.auto_mode_unchecked.filter(|&v| v),
        suppress_always_allow_rule: w.suppress_always_allow_rule,
        managed_rules_only: w.managed_rules_only.filter(|&v| v),
        no_sandbox: w.no_sandbox.filter(|&v| v),
        protected_file: w.protected_file,
        link_outside: decode_link_outside(w.link_outside),
        command_reason: w.command_reason,
        ask_rule_source: w.ask_rule_source,
        tool_warning: w.tool_warning,
        tool_use_id: w.tool_use_id,
        agent_id: w.agent_id,
        plugin: w.plugin,
        request_id: id.to_string(),
        requires_user_interaction: w.requires_user_interaction,
        server_prompt: w.server_prompt,
        computer_folder: decode_computer_folder(w.computer_folder),
        matched_ask_rule: w.matched_ask_rule.map(|rule| MatchedAskRule {
            source: rule.source,
            tool_name: rule.tool_name,
            rule_content: rule.rule_content,
        }),
    };
    Ok(InboundRequest::CanUseTool(Box::new(CanUseToolRequest {
        tool_name: w.tool_name,
        tool_input: w.input,
        options,
    })))
}

#[derive(Serialize)]
pub struct CanUseToolArgs<'a> {
    #[serde(rename = "toolName")]
    pub tool_name: &'a str,
    pub input: Option<&'a Raw>,
    pub options: &'a ToolPermissionOptions,
}

impl CanUseToolRequest {
    pub(super) fn input(&self) -> Raw {
        to_raw(&CanUseToolArgs {
            tool_name: &self.tool_name,
            input: self.tool_input.as_ref(),
            options: &self.options,
        })
    }

    pub(super) fn response(&self, answer: Option<&Raw>) -> Result<Raw, Error> {
        let answer = answer.map(|a| a.get()).unwrap_or_default();
        let mut result: Record<Raw> = parse(answer).map_err(|e| {
            Error::Other(format!("claudesdk: canUseTool answers with an object: {e}"))
        })?;
        let id = to_raw(&self.options.tool_use_id);
        match result.0.iter_mut().find(|(key, _)| key == "toolUseID") {
            Some((_, value)) => *value = id,
            None => result.push("toolUseID", id),
        }
        Ok(to_raw(&result))
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PermissionResult {
    #[serde(deserialize_with = "zero")]
    pub behavior: String,
    #[serde(
        rename = "updatedInput",
        deserialize_with = "present_raw",
        skip_serializing_if = "Option::is_none"
    )]
    pub updated_input: Option<Raw>,
    #[serde(rename = "updatedPermissions", skip_serializing_if = "Option::is_none")]
    pub updated_permissions: Option<Vec<PermissionUpdate>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interrupt: Option<bool>,
    #[serde(rename = "toolUseID", skip_serializing_if = "Option::is_none")]
    pub tool_use_id: Option<String>,
    #[serde(
        rename = "decisionClassification",
        skip_serializing_if = "Option::is_none"
    )]
    pub decision_classification: Option<String>,
}

pub const PERMISSION_ALLOW: &str = "allow";
pub const PERMISSION_DENY: &str = "deny";
pub const PERMISSION_ASK: &str = "ask";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PermissionUpdate {
    #[serde(rename = "type", deserialize_with = "zero")]
    pub update_type: String,
    #[serde(
        deserialize_with = "nullable_list",
        skip_serializing_if = "Null::is_absent"
    )]
    pub rules: Null<Vec<PermissionRuleValue>>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub behavior: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(
        deserialize_with = "nullable_list",
        skip_serializing_if = "Null::is_absent"
    )]
    pub directories: Null<Vec<String>>,
    #[serde(deserialize_with = "zero")]
    pub destination: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PermissionRuleValue {
    #[serde(rename = "toolName", deserialize_with = "zero")]
    pub tool_name: String,
    #[serde(
        rename = "ruleContent",
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub rule_content: Option<String>,
}
