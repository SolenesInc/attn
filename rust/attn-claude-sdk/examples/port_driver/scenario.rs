use std::collections::BTreeMap;

use attn_claude_sdk::claudesdk::Raw;
use serde::Deserialize;
use serde_json::Value;

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Scenario {
    pub queries: Vec<QuerySpec>,
    pub callbacks: Callbacks,
    pub mcp: BTreeMap<String, McpServer>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QuerySpec {
    pub entry: String,
    pub aborted: bool,
    pub prompt: String,
    pub startup_timeout: Option<u64>,
    pub options: Option<Raw>,
    pub claim: Option<Raw>,
    pub steps: Vec<Step>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Step {
    pub send: Option<Box<serde_json::value::RawValue>>,
    #[serde(rename = "await")]
    pub awaited: Option<String>,
    pub call: Option<String>,
    pub args: Vec<Raw>,
    #[serde(rename = "as")]
    pub handle: Option<String>,
    pub resolve: Option<String>,
    pub release: Option<String>,
    pub pause: bool,
    pub resume: bool,
    pub end: Option<String>,
    pub spare: Option<String>,
    pub kill: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Callbacks {
    pub can_use_tool: Vec<ToolAnswer>,
    pub hooks: BTreeMap<String, Vec<HookAnswer>>,
    pub on_elicitation: Vec<CallAnswer>,
    pub on_user_dialog: Vec<CallAnswer>,
    pub stderr: bool,
}

#[derive(Default, Clone, Deserialize)]
#[serde(default)]
pub struct CallAnswer {
    pub answer: Value,
    pub wait: String,
}

#[derive(Default, Clone, Deserialize)]
#[serde(default)]
pub struct ToolAnswer {
    pub tool: String,
    pub answer: Value,
    pub wait: String,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HookAnswer {
    pub matcher: String,
    pub timeout: Option<i64>,
    pub on_failure: String,
    pub answer: Value,
    pub wait: String,
}

#[derive(Default, Clone, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct McpServer {
    pub transport: String,
    pub create_sdk_mcp_server: bool,
    pub tools: Vec<McpTool>,
    pub resources: Vec<McpResource>,
    pub wait: BTreeMap<String, String>,
}

#[derive(Default, Clone, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct McpTool {
    pub name: String,
    pub description: String,
    pub input_schema: Option<Raw>,
    pub result: Option<Raw>,
    #[serde(rename = "throw")]
    pub throws: String,
}

#[derive(Default, Clone, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct McpResource {
    pub uri: String,
    pub name: String,
    pub mime_type: String,
    pub text: String,
}
