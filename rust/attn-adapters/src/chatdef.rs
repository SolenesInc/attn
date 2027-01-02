//! The agents that run as chats, and how attn starts and speaks to each.

mod downloads;

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

use attn_claude_sdk::claudesdk::{
    PERMISSION_MODE_ACCEPT_EDITS, PERMISSION_MODE_AUTO, PERMISSION_MODE_BYPASS_PERMISSIONS,
};
use attn_foundation::setting::{self, Setting};
use attn_harness::harness::{
    AGENT_CREDENTIAL_ENV, APPROVED_AGENT_TOOLS, ATTN_SERVER, AdapterFacts, AgentTools, Executable,
    Harness, ID, Options, Provider, Recovery, ServerTerminal, Signals, StateAuthority, TerminalID,
};
use attn_network::acp::{TOOL_OTHER, ToolCall};
use attn_ptyhost::harnesshost::Finish;
use attn_rt::gojson::{self, from_json};
use attn_rt::golang::{self, filepath, quote};
use serde_json::{Value, json};

pub use downloads::Download;

use crate::codex::CodexSetting;
use crate::opencode::attn_server;
use crate::{claude, codex, marks, server};

type Env = fn(Option<&AgentTools>) -> Vec<String>;

/// From a model and its context window to the tokens at which the agent compacts.
type AutoCompact = fn(&str, i64) -> i64;

/// A tool of an MCP server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerTool {
    pub server: String,
    pub tool: String,
}

impl ServerTool {
    /// The tool that a name in the form mcp__<server>__<tool> names.
    pub fn named(name: &str) -> Option<ServerTool> {
        let (server, tool) = name.strip_prefix("mcp__")?.split_once("__")?;
        ServerTool::of(server, tool)
    }

    fn of(server: &str, tool: &str) -> Option<ServerTool> {
        (!server.is_empty() && !tool.is_empty()).then(|| ServerTool {
            server: server.into(),
            tool: tool.into(),
        })
    }
}

fn title_of_other(call: &ToolCall) -> Option<&str> {
    let kind = call.kind.as_deref().unwrap_or(TOOL_OTHER);
    call.title.as_deref().filter(|_| kind == TOOL_OTHER)
}

fn named_in_title(call: &ToolCall) -> Option<ServerTool> {
    ServerTool::named(title_of_other(call)?)
}

pub mod permission_mode {
    pub const ACCEPT_EDITS: &str = "accept_edits";
    pub const AUTO: &str = "auto";
    pub const YOLO: &str = "yolo";

    /// From the most careful to the least.
    pub const ALL: [&str; 3] = [ACCEPT_EDITS, AUTO, YOLO];
}
use permission_mode::{ACCEPT_EDITS, AUTO, YOLO};

/// How a harness takes its chat back to an earlier message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoesBack {
    /// It opens a copy of the session that ends there.
    InCopy,
    /// Its server makes that copy.
    InServerCopy,
    /// attn shortens the session's file, and keeps a copy of the whole one.
    InFile,
    /// The agent cuts its only session at a cursor that it gave, for good.
    AtCursor,
}

impl GoesBack {
    /// Whether the turns that leave stay with the harness, so that the chat can bring them back.
    pub fn keeps_turns(self) -> bool {
        self != GoesBack::AtCursor
    }
}

#[derive(Clone)]
pub struct Definition {
    pub protocol: Protocol,
    /// A session that takes instructions, has had a turn and is opened again with other ones shows them to the model only
    /// once it compacts, as codex-acp 2.13.0 with codex 0.172.0 did.
    pub reloads_at_compaction: bool,
    /// The setting that offers the harness, besides chat_agents_enabled.
    pub feature: Option<&'static Setting>,
    /// How a chat host ends the program, instead of at once.
    pub close: Option<Finish>,
    pub harness: Harness,
    pub executable: Executable,
    pub args: Vec<&'static str>,
    env: Option<Env>,
    pub http_tools: bool,
    pub attn_server_in_env: bool,
    pub map_at_launch: bool,
    pub pi_command: &'static str,
    pub approved_prefix: &'static str,
    /// Tells which server's tool a call is of, from what an agent that speaks ACP reports of the call.
    pub server_tool: fn(&ToolCall) -> Option<ServerTool>,
    pub skill_prefix: &'static str,
    pub marks_background: bool,
    /// Whether its chats can go back to any earlier message, and how. Without it, see [Definition::way_back].
    pub goes_back: Option<GoesBack>,
    /// The pool of ACP's quota/status that holds the limits of the account's plan.
    pub plan_pool: Option<&'static str>,
    /// Whether its agent answers a question beside the conversation, such as for a note about turns that leave.
    pub answers_beside: bool,
    /// See [AdapterFacts::goes_on_after_close].
    pub goes_on_after_close: bool,
    /// See [AdapterFacts::shared_chat_server].
    pub shared_server: Option<fn(&str) -> TerminalID>,
    pub steers_by_prompt: bool,
    pub stop_drops_steers: bool,
    pub instructions_meta: Vec<&'static str>,
    pub startup_meta: Vec<&'static str>,
    pub models: bool,
    pub efforts: EffortSource,
    pub login: Option<Terminal>,
    pub logout: Option<Terminal>,
    pub sign_in_unconfirmed: bool,
    /// From attn's permission modes to the harness's.
    pub modes: BTreeMap<&'static str, &'static str>,
    pub download: Option<Download>,
    pub updates_itself: bool,
    auto_compact: Option<AutoCompact>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    Acp,
    StreamJson,
    AttnxServe,
}

impl Protocol {
    pub fn as_str(self) -> &'static str {
        match self {
            Protocol::Acp => "acp",
            Protocol::StreamJson => "stream-json",
            Protocol::AttnxServe => "attnx-serve",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EffortSource {
    #[default]
    None,
    /// The probe sets its session to each listed model in turn and reads thought_level from each answer, as codex-acp
    /// 2.13.0, pi-acp 0.0.36 and agy 1.5.24 offer only the current model's efforts there.
    BySwitching,
    /// Model discovery reads each model's efforts from one answer, as Claude Code 2.1.353 lists them in
    /// supportedEffortLevels of initialize and attnx in efforts of attnx models.
    InDiscovery,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Terminal {
    pub of_terminal: bool,
    pub beside: &'static str,
    pub args: Vec<&'static str>,
}

fn executable(default: &str, env: &str, own: &str) -> Executable {
    Executable {
        default: default.into(),
        env: env.into(),
        own: own.into(),
    }
}

/// A definition with nothing set but what each one names.
fn definition(protocol: Protocol, harness: Harness, executable: Executable) -> Definition {
    Definition {
        protocol,
        reloads_at_compaction: false,
        feature: None,
        close: None,
        harness,
        executable,
        args: Vec::new(),
        env: None,
        http_tools: true,
        attn_server_in_env: false,
        map_at_launch: false,
        pi_command: "",
        approved_prefix: "",
        server_tool: named_in_title,
        skill_prefix: "",
        marks_background: false,
        goes_back: None,
        plan_pool: None,
        answers_beside: false,
        goes_on_after_close: false,
        shared_server: None,
        steers_by_prompt: false,
        stop_drops_steers: false,
        instructions_meta: Vec::new(),
        startup_meta: Vec::new(),
        models: true,
        efforts: EffortSource::None,
        login: None,
        logout: None,
        sign_in_unconfirmed: false,
        modes: BTreeMap::new(),
        download: None,
        updates_itself: false,
        auto_compact: None,
    }
}

fn claude_code() -> Definition {
    let executable = executable("claude", "ATTN_CLAUDE_CHAT_EXECUTABLE", "");
    Definition {
        approved_prefix: "mcp__attn__",
        map_at_launch: true,
        marks_background: true,
        goes_back: Some(GoesBack::InCopy),
        answers_beside: true,
        efforts: EffortSource::InDiscovery,
        modes: BTreeMap::from([
            (ACCEPT_EDITS, PERMISSION_MODE_ACCEPT_EDITS),
            (AUTO, PERMISSION_MODE_AUTO),
            (YOLO, PERMISSION_MODE_BYPASS_PERMISSIONS),
        ]),
        ..definition(Protocol::StreamJson, claude::harness(), executable)
    }
}

/// Codex reports 95% of a model's window as the window (codex protocol/src/openai_models.rs,
/// effective_context_window_percent). attn asks Codex for async_compaction at 85% of the resolved window (codex
/// core/src/session/async_compaction.rs; default 65% in features/src/feature_configs.rs, 85% chosen in ask a-gg4vwr).
const CODEX_REPORTED_PERCENT: i64 = 95;
const CODEX_COMPACT_PERCENT: i64 = 85;

/// OpenCode 2.4.5 keeps the larger of 15% of the window and 16,000 tokens free (core/src/session/compaction.ts).
const OPEN_CODE_RESERVE_PERCENT: i64 = 15;
const OPEN_CODE_RESERVE_FLOOR: i64 = 16_000;

/// pi 1.3.0 compacts 16,384 tokens short of the window (core/settings-defaults.js).
const PI_COMPACT_RESERVE: i64 = 16_384;

/// Zero for an agent whose point of compaction attn does not know, or learns from the agent itself, as Claude Code's.
pub fn compact_threshold(id: &str, model: &str, window: i64) -> i64 {
    let compacts = of(id).and_then(|def| def.auto_compact);
    match compacts {
        Some(at) if window > 0 => at(model, window),
        _ => 0,
    }
}

fn approved_tools(prefix: &str) -> Vec<String> {
    let named = APPROVED_AGENT_TOOLS.map(|tool| format!("{prefix}{tool}"));
    named.into()
}

/// An agent that reads its skills from the folder that agents share.
fn agents_harness(id: &str, display_name: &str) -> Harness {
    Harness {
        id: id.into(),
        display_name: display_name.into(),
        skill_dirs: Some(Arc::new(|_, home| {
            Ok(vec![filepath::join(&[home, ".agents", "skills"])])
        })),
        ..Harness::default()
    }
}

fn codex_chat() -> Definition {
    let executable = executable(
        "codex-acp",
        "ATTN_CODEX_CHAT_EXECUTABLE",
        "node_modules/.bin/codex-acp",
    );
    let beside_codex = |args: &[&'static str]| {
        Some(Terminal {
            of_terminal: true,
            beside: "codex",
            args: args.into(),
        })
    };
    Definition {
        download: Some(downloads::codex_acp()),
        answers_beside: true,
        attn_server_in_env: true,
        map_at_launch: true,
        goes_back: Some(GoesBack::AtCursor),
        plan_pool: Some("codex"),
        server_tool: codex_server_tool,
        efforts: EffortSource::BySwitching,
        login: beside_codex(&["login", "--device-auth"]),
        logout: beside_codex(&["logout"]),
        modes: BTreeMap::from([
            (ACCEPT_EDITS, "workspace-write"),
            (AUTO, "agent"),
            (YOLO, "workspace-write"),
        ]),
        env: Some(codex_env),
        skill_prefix: "$",
        reloads_at_compaction: true,
        auto_compact: Some(|_, window| {
            window.wrapping_mul(CODEX_COMPACT_PERCENT) / CODEX_REPORTED_PERCENT
        }),
        ..definition(Protocol::Acp, codex::harness(), executable)
    }
}

from_json! {
    struct CodexServerCall {
        server: String,
        tool: String,
    }

    struct AgyServerCall {
        #[serde(rename = "ServerName")]
        server: String,
        #[serde(rename = "ToolName")]
        tool: String,
    }
}

/// codex-acp 2.13.0 puts both names in the input of a call that it reports as a command (McpToolReporter.ts).
fn codex_server_tool(call: &ToolCall) -> Option<ServerTool> {
    let named: CodexServerCall = gojson::read(call.raw_input.text().as_bytes())?;
    ServerTool::of(&named.server, &named.tool)
}

fn codex_env(attn: Option<&AgentTools>) -> Vec<String> {
    let compaction = json!({
        "enabled": true,
        "model_async_compact_threshold_percent": CODEX_COMPACT_PERCENT,
    });
    let mut config: BTreeMap<String, Value> = BTreeMap::from([
        ("features".into(), json!({ "async_compaction": compaction })),
        ("suppress_unstable_features_warning".into(), true.into()),
    ]);
    if let Some(attn) = attn {
        let credential = CodexSetting::new("bearer_token_env_var", AGENT_CREDENTIAL_ENV);
        let server = codex::codex_agent_tool_server(&attn.url, credential);
        config.extend(
            server
                .into_iter()
                .map(|setting| (setting.key, setting.value)),
        );
    }
    let config = golang::json(&config).expect("a map of JSON values is JSON");
    vec![format!("CODEX_CONFIG={config}")]
}

const AGY_ATTN_PREFIX: &str = "mcp_attn_";
const AGY_SERVER_CALLER: &str = "call_mcp_tool";

/// agy 1.5.27 calls the tools of servers by way of one of its own. In the names of 1.5.25, mcp_<server>_<tool>, only a
/// server that attn knows can be told from its tool.
fn agy_server_tool(call: &ToolCall) -> Option<ServerTool> {
    if let Some(tool) = call.name.strip_prefix(AGY_ATTN_PREFIX) {
        return ServerTool::of(ATTN_SERVER, tool);
    }
    if call.name != AGY_SERVER_CALLER {
        return None;
    }
    let named: AgyServerCall = gojson::read(call.raw_input.text().as_bytes())?;
    ServerTool::of(&named.server, &named.tool)
}

/// agy steers by a second session/prompt: agy 1.5.25 ended the first with end_turn at once and answered the second when the
/// whole turn ended, in 4 of 4 live runs.
fn agy() -> Definition {
    let harness = Harness {
        logo: marks::antigravity(),
        provider: Some(Provider {
            id: "agy".into(),
            name: "Antigravity".into(),
            logo: marks::antigravity(),
        }),
        ..agents_harness("agy", "agy")
    };
    let executable = executable("agy", "ATTN_AGY_CHAT_EXECUTABLE", "antigravity");
    Definition {
        download: Some(downloads::antigravity_cli()),
        args: vec!["acp"],
        map_at_launch: true,
        approved_prefix: AGY_ATTN_PREFIX,
        server_tool: agy_server_tool,
        steers_by_prompt: true,
        instructions_meta: vec!["antigravity", "systemPrompt", "append"],
        efforts: EffortSource::BySwitching,
        modes: BTreeMap::from([
            (ACCEPT_EDITS, "accept-edits"),
            (AUTO, "auto"),
            (YOLO, "accept-edits"),
        ]),
        updates_itself: true,
        ..definition(Protocol::Acp, harness, executable)
    }
}

/// Lets an OpenCode agent edit files alone and makes it ask before its other calls. The .env patterns are OpenCode's
/// defaults, which an agent's own rules replace. OpenCode takes the last rule that matches a call.
fn open_code_asks() -> String {
    let allowed = approved_tools(OPEN_CODE_ATTN_PREFIX).into_iter();
    let allowed: String = allowed
        .map(|tool| format!(",{}:\"allow\"", quote(&tool)))
        .collect();
    let rules = r#""*":"ask","read":{"*":"allow","*.env":"ask","*.env.*":"ask","*.env.example":"allow"},"edit":"allow","list":"allow","glob":"allow","grep":"allow","skill":"allow","todowrite":"allow","todoread":"allow""#;
    format!("{rules}{allowed}")
}

/// Adds the agent of Accept edits, as OpenCode's own build agent asks about no command, and the one subagent it may start,
/// as OpenCode's own subagents ask about none either.
fn open_code_agents() -> String {
    let asks = open_code_asks();
    [
        r#"{"accept-edits":{"mode":"primary","description":"Edits files alone and asks before its other calls.","permission":{"#,
        &asks,
        r#","subagent":{"*":"deny","accept-edits-helper":"allow"}}},"accept-edits-helper":{"mode":"subagent","description":"General-purpose agent for research and tasks of several steps.","permission":{"#,
        &asks,
        r#","subagent":"deny"}}}"#,
    ]
    .concat()
}

fn open_code_env(attn: Option<&AgentTools>) -> Vec<String> {
    let server = attn.map(|attn| {
        let credential = format!("{{env:{AGENT_CREDENTIAL_ENV}}}");
        let servers = json!({"servers": {ATTN_SERVER: attn_server(&attn.url, &credential)}});
        format!(r#","mcp":{servers}"#)
    });
    let (agents, server) = (open_code_agents(), server.unwrap_or_default());
    let config = format!(r#"{{"agent":{agents}{server}}}"#);
    vec![format!("OPENCODE_CONFIG_CONTENT={config}")]
}

const OPEN_CODE_ATTN_PREFIX: &str = "attn_";

/// In OpenCode's names, <server>_<tool>, only a server that attn knows can be told from its tool.
fn open_code_server_tool(call: &ToolCall) -> Option<ServerTool> {
    let tool = title_of_other(call)?.strip_prefix(OPEN_CODE_ATTN_PREFIX)?;
    ServerTool::of(ATTN_SERVER, tool)
}

pub const OPEN_CODE_ID: &str = "opencode";

fn open_code() -> Definition {
    let executable = executable("opencode", "ATTN_OPENCODE_CHAT_EXECUTABLE", "opencode");
    let auth = |command| {
        Some(Terminal {
            args: vec!["auth", command],
            ..Terminal::default()
        })
    };
    Definition {
        download: Some(downloads::open_code()),
        answers_beside: true,
        args: vec!["acp"],
        login: auth("login"),
        logout: auth("logout"),
        sign_in_unconfirmed: true,
        attn_server_in_env: true,
        goes_back: Some(GoesBack::InServerCopy),
        server_tool: open_code_server_tool,
        env: Some(open_code_env),
        modes: BTreeMap::from([(ACCEPT_EDITS, "accept-edits"), (YOLO, "build")]),
        auto_compact: Some(|_, window| {
            let share = window.wrapping_mul(OPEN_CODE_RESERVE_PERCENT) / 100;
            window - share.max(OPEN_CODE_RESERVE_FLOOR)
        }),
        ..definition(
            Protocol::Acp,
            agents_harness(OPEN_CODE_ID, "OpenCode"),
            executable,
        )
    }
}

fn pi() -> Definition {
    let executable = executable(
        "pi-acp",
        "ATTN_PI_CHAT_EXECUTABLE",
        "node_modules/.bin/pi-acp",
    );
    Definition {
        download: Some(downloads::pi_acp()),
        answers_beside: true,
        attn_server_in_env: true,
        map_at_launch: true,
        pi_command: "pi",
        goes_back: Some(GoesBack::InFile),
        skill_prefix: "skill:",
        efforts: EffortSource::BySwitching,
        startup_meta: vec!["piAcp", "startupInfo"],
        stop_drops_steers: true,
        modes: BTreeMap::from([(YOLO, "")]),
        auto_compact: Some(|_, window| window - PI_COMPACT_RESERVE),
        ..definition(Protocol::Acp, agents_harness("pi", "Pi"), executable)
    }
}

pub const ATTNX_SERVER_TERMINAL_PREFIX: &str = "attnx-server-";

fn attnx_server_terminal(profile: &str) -> TerminalID {
    server::terminal_id(ATTNX_SERVER_TERMINAL_PREFIX, profile)
}

/// attnx's modes say which tools attnx serve runs without asking: the ones for files, or every one.
fn attnx() -> Definition {
    let executable = executable("attnx", "ATTN_ATTNX_CHAT_EXECUTABLE", "attnx");
    Definition {
        feature: Some(&setting::ATTNX_CHAT_ENABLED),
        map_at_launch: true,
        approved_prefix: "mcp__attn__",
        marks_background: true,
        goes_back: Some(GoesBack::InCopy),
        answers_beside: true,
        goes_on_after_close: true,
        shared_server: Some(attnx_server_terminal),
        efforts: EffortSource::InDiscovery,
        modes: BTreeMap::from([(ACCEPT_EDITS, "files"), (YOLO, "*")]),
        ..definition(
            Protocol::AttnxServe,
            agents_harness("attnx", "Attnx"),
            executable,
        )
    }
}

static DEFINITIONS: LazyLock<Vec<Definition>> = LazyLock::new(|| {
    vec![
        claude_code(),
        codex_chat(),
        agy(),
        open_code(),
        pi(),
        attnx(),
    ]
});

pub fn definitions() -> &'static [Definition] {
    &DEFINITIONS
}

pub fn of(id: &str) -> Option<&'static Definition> {
    definitions().iter().find(|def| def.id() == id)
}

impl Definition {
    /// How its chats go back to a message that a session was marked before. Every agent that speaks ACP can give cursors.
    pub fn way_back(&self) -> Option<GoesBack> {
        let speaks_acp = self.protocol == Protocol::Acp;
        self.goes_back.or(speaks_acp.then_some(GoesBack::AtCursor))
    }

    pub fn id(&self) -> &ID {
        &self.harness.id
    }

    pub fn approved_tools(&self) -> Vec<String> {
        match self.approved_prefix {
            "" => Vec::new(),
            prefix => approved_tools(prefix),
        }
    }

    /// Whether the call is of a tool of attn's that no person is asked about.
    pub fn approves(&self, call: &ToolCall) -> bool {
        let of_attn = (self.server_tool)(call).filter(|named| named.server == ATTN_SERVER);
        of_attn.is_some_and(|named| {
            let name = [self.approved_prefix, &named.tool].concat();
            self.approved_tools().contains(&name)
        })
    }

    /// Empty for a harness whose commands name no skills.
    pub fn command_kind(&self, name: &str) -> &'static str {
        match self.skill_prefix {
            "" => "",
            prefix if name.starts_with(prefix) => "skill",
            _ => "command",
        }
    }

    pub fn provider_id(&self) -> &str {
        let named = self.harness.provider.as_ref().map(|provider| &provider.id);
        named.filter(|id| !id.is_empty()).unwrap_or(self.id())
    }

    pub fn permission_modes(&self) -> Vec<&'static str> {
        let mut modes = permission_mode::ALL.to_vec();
        modes.retain(|mode| self.modes.contains_key(mode));
        modes
    }

    /// The mode a chat uses under this harness: the picked one, YOLO when none is picked, or else the harness's most
    /// careful one.
    pub fn permission_mode(&self, picked: &str) -> &'static str {
        if picked.is_empty() {
            return YOLO;
        }
        let modes = self.permission_modes();
        let taken = modes.iter().find(|mode| **mode == picked);
        taken.copied().unwrap_or(modes[0])
    }

    pub fn chat_mode_for(&self, agent_mode: &str) -> Option<&'static str> {
        if agent_mode.is_empty() {
            return None;
        }
        permission_mode::ALL
            .into_iter()
            .find(|mode| self.modes.get(mode) == Some(&agent_mode))
    }

    pub fn wider_permission_mode(&self, agent_mode: &str, wanted: &str) -> Option<&'static str> {
        let actual = self.chat_mode_for(agent_mode)?;
        let wanted = self.permission_mode(wanted);
        let rank = |mode: &str| permission_mode::ALL.iter().position(|&m| m == mode);
        (rank(actual)? > rank(wanted)?).then_some(actual)
    }

    pub fn extra_env(&self, attn: Option<&AgentTools>) -> Vec<String> {
        self.env.map(|env| env(attn)).unwrap_or_default()
    }

    pub fn facts(&self) -> AdapterFacts {
        let modes = self.permission_modes();
        AdapterFacts {
            options: Options {
                yolo: modes.len() > 1 && modes.contains(&YOLO),
                initial_prompt: true,
                model_pin: self.models,
                effort_pin: self.efforts != EffortSource::None,
                ..Options::default()
            },
            model_discovery: self.models,
            executable: self.executable.clone(),
            signals: Signals {
                state_authority: StateAuthority::ByHarness,
                ..Signals::default()
            },
            recovery: Recovery::ByServer,
            activity: true,
            conversation_is_session: true,
            goes_on_after_close: self.goes_on_after_close,
            shared_chat_server: self
                .shared_server
                .map(|terminal| Arc::new(terminal) as ServerTerminal),
            agent_tools: self.http_tools,
            ..AdapterFacts::default()
        }
    }
}
