//! attn's tools, which an agent calls over HTTP with the rights of its session.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock};
use std::time::Instant;

use attn_asks::reading;
use attn_foundation::command::{Caller, GuideArgs, LaunchTool, Refusal, SkillArgs, Then};
use attn_foundation::{buildinfo, command, setting};
use attn_harness::harness::{AgentTools, launch_carries_map};
use attn_modules::catalog::{Effect, SearchDoc, SearchIndex, receipt_of};
use attn_network::answers::{HttpBody, answer, runs_after};
use attn_network::json::Raw;
use attn_network::mcpserver::{Annotations, Answer, Schema, Served, Server, Tool};
use attn_rt::golang::duration_string;
use attn_rt::{BoxFuture, CancelCtx, golang};
use attn_script::RESULT_TEXT;
use hyper::body::Incoming;
use hyper::header::{AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue, X_CONTENT_TYPE_OPTIONS};
use hyper::{Request, Response, StatusCode};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::oneshot;

use crate::agent_credential::{CalledFrom, ToolCaller};
use crate::prelude::*;
use crate::react::REACT;
use crate::say::SAY;
use attnd_base::agents::agent_script::{ScriptTool, cut_end, script_answer};
use attnd_base::agents::agent_tools::{
    AgentCall, check_arguments, schema, text, tool_catalog, tool_json,
};
use attnd_macros::methods;
use attnd_state::agents::agent_tools::{AgentTool, Audience, OfferedTools, ToolDefinition};
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub const DO_TOOL: &str = "attn_do";

pub const RECORD_TOOL: &str = "attn_record";

const LOGGED_TEXT_CHARS: usize = 1_000; // The longest of 364 refusals in the agent tools' wire tests was 357.

pub fn register(f: &mut Features) {
    f.http("/mcp", Daemon::serve_agent_tools);
    f.catalog("skill", |d, _, caller, args: SkillArgs| async move {
        reading::run_skill(&caller, &args, |name| d.command_rules(name))
    });
    f.catalog("guide", |_, _, _, args: GuideArgs| async move {
        reading::run_guide(&args)
    });
}

#[derive(Default, Deserialize)]
pub struct ScriptToolDefinition {
    pub title: String,
    pub description: String,
    pub script: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct ToolCatalog {
    pub name: String,
    description: String,
    /// By the settings that are on, of those in `instruction_settings`, for non-chat sessions.
    instructions: HashMap<String, String>,
    /// By the settings that are on, of those in `instruction_settings`, for chat sessions.
    chat_instructions: HashMap<String, String>,
    instruction_settings: Vec<String>,
    #[serde(rename = "do")]
    act: ScriptToolDefinition,
    pub read: ScriptToolDefinition,
    record: ScriptToolDefinition,
    tools: Vec<ToolDefinition>,
}

impl ToolCatalog {
    pub fn instructions_for(&self, settings_key: &str, is_chat: bool) -> String {
        let map = match is_chat {
            true => &self.chat_instructions,
            false => &self.instructions,
        };
        map.get(settings_key).cloned().unwrap_or_default()
    }

    pub fn record_tool(&self, include_chat_place: bool) -> Tool {
        let mut tool = self.record.offered(RECORD_TOOL);
        if !include_chat_place {
            tool.description = tool.description.replace(", chat_place", "");
        }
        tool
    }
}

pub static DEFINITIONS: LazyLock<ToolCatalog> = LazyLock::new(|| {
    let generated = include_str!("../../../../internal/daemon/agent_tools_generated.json");
    serde_json::from_str(generated).expect("the generated definitions of the tools are valid")
});

#[methods]
impl Audience {
    fn is_served(self, def: &ToolDefinition) -> bool {
        match self {
            Audience::Agents => !def.clients_only,
            Audience::Clients => def.external,
        }
    }
}

/// What a bot has in its own chat with the user and not in the chats of its routines.
const OWN_CHAT_TOOLS: [&str; 3] = [SAY, REACT, "bot_msg"];

static BOT_TOOLS: LazyLock<Vec<AgentTool>> = LazyLock::new(|| {
    let tools = DEFINITIONS.tools.iter();
    let tools = tools.filter(|def| def.bots_only);
    tools.cloned().map(AgentTool::new).collect()
});

#[methods]
impl ToolDefinition {
    /// The definition without the arguments whose settings are off.
    fn with(&self, on: impl Fn(&str) -> bool) -> ToolDefinition {
        let Some(whole) = tool_catalog().command(&self.command) else {
            return self.clone();
        };
        let command = whole.with(on);
        if command.args.len() == whole.args.len() {
            return self.clone();
        }
        let mut input: Value = self.input_schema.read().unwrap_or_default();
        let mut args = self.args.clone();
        if let Some(properties) = input.get_mut("properties").and_then(Value::as_object_mut) {
            let kept: HashSet<&str> = command.args.iter().map(|arg| &arg.name[..]).collect();
            for arg in whole
                .args
                .iter()
                .filter(|arg| !kept.contains(&arg.name[..]))
            {
                properties.remove(&arg.name);
                args.remove(&format!("{}?", arg.name));
            }
        }
        ToolDefinition {
            input_schema: Raw::of(&input),
            args,
            signature: tool_catalog().signature(&command),
            ..self.clone()
        }
    }

    fn offered(&self) -> Tool {
        Tool {
            name: self.name.clone(),
            title: self.title.clone(),
            description: self.description.clone(),
            input_schema: self.input_schema.clone(),
            annotations: Some(Annotations {
                title: self.title.clone(),
                read_only_hint: self.effect == Effect::READ,
            }),
            meta: claude_code_meta(),
        }
    }

    fn search_doc(&self) -> SearchDoc {
        let family = self.command.split(' ').next().unwrap_or_default();
        SearchDoc {
            name: self.name.clone(),
            family: family.into(),
            effect: self.effect.clone(),
            signature: self.signature.clone(),
            summary: self.title.clone(),
            description: self.description.clone(),
            args: self.search_args(),
        }
    }
}

impl ScriptToolDefinition {
    pub fn offered(&self, name: &str) -> Tool {
        let input = json!({
            "type": "object",
            "properties": {"script": {"type": "string", "description": self.script}},
            "required": ["script"],
            "additionalProperties": false,
        });
        Tool {
            name: name.into(),
            title: self.title.clone(),
            description: self.description.clone(),
            input_schema: Raw::of(&input),
            annotations: Some(Annotations {
                title: self.title.clone(),
                read_only_hint: false,
            }),
            meta: claude_code_meta(),
        }
    }
}

pub fn claude_code_meta() -> std::collections::BTreeMap<String, Value> {
    [
        ("anthropic/alwaysLoad".into(), json!(true)),
        ("anthropic/maxResultSizeChars".into(), json!(RESULT_TEXT)),
    ]
    .into()
}

#[methods]
impl OfferedTools {
    fn new(to: Audience, on: impl Fn(&str) -> bool) -> OfferedTools {
        let mut tools = HashMap::new();
        let mut names = Vec::new();
        let mut docs = Vec::new();
        let offered = DEFINITIONS.tools.iter().filter(|def| to.is_served(def));
        let offered = offered.filter(|def| !def.bots_only);
        for def in offered.filter(|def| def.setting.is_empty() || on(&def.setting)) {
            let def = def.with(&on);
            names.push(def.name.clone());
            docs.push(def.search_doc());
            let tool = AgentTool::new(def);
            tools.insert(tool.def.name.clone(), tool);
        }
        OfferedTools {
            tools,
            names,
            search: SearchIndex::new(docs),
        }
    }
}

#[methods]
impl AgentTool {
    fn new(def: ToolDefinition) -> AgentTool {
        AgentTool {
            effect: def.effect.clone(),
            input: Arc::new(schema(&def.name, &def.input_schema)),
            receipt: Arc::new(receipt_of(&def.receipt)),
            def: Arc::new(def),
        }
    }

    /// The tool as the commands that teach an agent about attn name it.
    fn taught(&self) -> LaunchTool {
        let (first, rest) = self.def.title.split_at(1);
        LaunchTool {
            name: self.def.name.clone(),
            map_line: format!("- {}{rest}: {}", first.to_uppercase(), self.def.name),
            rules: self.def.full_rules(),
        }
    }
}

pub fn refusal_text(refusal: &Refusal) -> String {
    let catalog = tool_catalog();
    let mut text = format!("{}: {}", refusal.code, catalog.tool_text(&refusal.message));
    if !refusal.fix.is_empty() {
        text += &format!("\nFix: {}", catalog.tool_text(&refusal.fix));
    }
    text
}

pub fn refused(refusal: &Refusal) -> Answer {
    Answer {
        content: text(refusal_text(refusal)),
        is_error: true,
    }
}

/// The token of a request that carries one.
pub fn bearer(headers: &HeaderMap) -> Option<String> {
    let sent = headers.get(AUTHORIZATION)?;
    let sent = String::from_utf8_lossy(sent.as_bytes());
    let (scheme, token) = sent.trim().split_once(' ')?;
    let token = token.trim();
    (scheme.eq_ignore_ascii_case("Bearer") && !token.is_empty()).then(|| token.into())
}

fn unauthorized(why: &str) -> Response<HttpBody> {
    let mut response = answer(StatusCode::UNAUTHORIZED, format!("{why}\n"));
    let headers = response.headers_mut();
    let plain = HeaderValue::from_static("text/plain; charset=utf-8");
    headers.insert(CONTENT_TYPE, plain);
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    response
}

#[methods]
impl Daemon {
    /// The call goes on to its end when the agent hangs up, with its context cancelled, so what a command changed is still logged and followed up.
    async fn serve_agent_tools(self: Arc<Self>, request: Request<Incoming>) -> Response<HttpBody> {
        let d = self.clone();
        self.serve_to_end("agent tools", |ctx| async move {
            d.answer_agent_tools(ctx, request).await
        })
        .await
    }

    pub async fn serve_to_end<F>(
        &self,
        name: &str,
        answering: impl FnOnce(CancelCtx) -> F,
    ) -> Response<HttpBody>
    where
        F: Future<Output = Response<HttpBody>> + Send + 'static,
    {
        let (ctx, _connected) = self.life.ctx().with_cancel();
        let (served, waiting) = oneshot::channel();
        let answering = answering(ctx);
        let running = self.life.go(name, async move {
            let _ = served.send(answering.await);
        });
        match waiting.await {
            Ok(response) => response,
            Err(_) if running => answer(StatusCode::INTERNAL_SERVER_ERROR, ""),
            Err(_) => answer(StatusCode::SERVICE_UNAVAILABLE, ""),
        }
    }

    async fn answer_agent_tools(
        self: &Arc<Self>,
        ctx: CancelCtx,
        request: Request<Incoming>,
    ) -> Response<HttpBody> {
        let (method, path) = (request.method().clone(), request.uri().path().to_string());
        let caller = match bearer(request.headers()) {
            None => Err("no bearer token".to_string()),
            Some(token) => {
                let caller = self.tool_caller(&token).await;
                caller.map_err(|err| format!("invalid token: {err}"))
            }
        };
        let caller = match caller {
            Ok(caller) => caller,
            Err(why) => {
                self.logf(&format!("agent tools: {method} {path} refused: {why}"));
                return unauthorized(&why);
            }
        };
        let (who, is_chat, session) = (
            caller.who.clone(),
            caller.is_chat,
            match &caller.from {
                CalledFrom::Caller(caller) => caller.session.clone(),
                CalledFrom::ChatDriver {
                    main_session_id, ..
                } => main_session_id.clone(),
                CalledFrom::EachCall { .. } => String::new(),
            },
        );
        let query = request.uri().query().unwrap_or_default();
        let carries_map = launch_carries_map(query);
        let launch = self.launch_tools(&session).await;
        let include_chat_place = is_chat && self.on(&setting::MODULES_ENABLED);
        let server = self.agent_tool_server(&launch, include_chat_place);
        #[expect(clippy::disallowed_methods, reason = "it times a request, for the log")]
        let started = Instant::now();
        let mut after = Vec::new();
        let instructions = || match carries_map {
            true => String::new(),
            false => self.agent_instructions(is_chat),
        };
        let (ctx, follows) = (&ctx, &mut after);
        let call = |tool: String, arguments, meta| async move {
            let (answer, then) = self
                .call_agent_tool(ctx, caller, launch, &tool, arguments, meta)
                .await;
            *follows = then;
            answer
        };
        let served = server.serve(request, instructions, call);
        let served = served.await;
        if ["initialize", "tools/list"].contains(&&served.method[..]) {
            let took = golang::round(started.elapsed(), std::time::Duration::from_micros(1));
            self.logf(&format!(
                "agent tools: {} for {who} (session {session}) in {}",
                served.method,
                duration_string(took)
            ));
        }
        self.answered_call(served, after)
    }

    /// The answer of a tool server, with what follows once it is on the wire.
    pub fn answered_call(&self, served: Served, after: Vec<BoxFuture<()>>) -> Response<HttpBody> {
        let response = served
            .response
            .map(|body| answer(StatusCode::OK, body).into_body());
        if after.is_empty() {
            return response;
        }
        let held = self.clock.hold();
        let follow = async move {
            for then in after {
                then.await;
            }
            drop(held);
        };
        runs_after(&self.life, response, Box::pin(follow))
    }

    pub fn offered_tools(&self, to: Audience) -> Arc<OfferedTools> {
        static SETTINGS: LazyLock<Vec<String>> = LazyLock::new(|| tool_catalog().tool_settings());
        let on = self.settings_on(&SETTINGS);
        let key = (to, on.join(","));
        if let Some(held) = self.agents.tools.offered.lock().get(&key) {
            return held.clone();
        }
        let built = Arc::new(OfferedTools::new(to, |key| on.iter().any(|on| on == key)));
        let mut offered = self.agents.tools.offered.lock();
        offered.entry(key).or_insert(built).clone()
    }

    fn settings_on(&self, keys: &[String]) -> Vec<String> {
        let on = |key: &&String| {
            setting::lookup(key).is_some_and(|setting| setting::parse_bool(&self.setting(setting)))
        };
        keys.iter().filter(on).cloned().collect()
    }

    /// The tools that this agent is offered and not every agent is. A routine's chat has nobody to write to with say or to react to.
    async fn launch_tools(&self, session: &str) -> Vec<AgentTool> {
        let Some(bot) = self.bot_running(session).await else {
            return Vec::new();
        };
        let own_chat = bot.session_id == *session;
        let tools = BOT_TOOLS.iter();
        let tools = tools.filter(|tool| own_chat || !OWN_CHAT_TOOLS.contains(&&*tool.def.command));
        tools.cloned().collect()
    }

    fn agent_tool_server(
        self: &Arc<Self>,
        launch: &[AgentTool],
        include_chat_place: bool,
    ) -> Arc<Server> {
        let added: Vec<_> = launch.iter().map(|tool| tool.def.name.clone()).collect();
        let key = format!("{include_chat_place}:{}", added.join(","));
        let mut servers = self.agents.tools.servers.lock();
        let server = servers.entry(key).or_insert_with(|| {
            let mut tools = vec![
                DEFINITIONS.record_tool(include_chat_place),
                DEFINITIONS.act.offered(DO_TOOL),
            ];
            let own = DEFINITIONS.tools.iter();
            let own = own.filter(|def| def.tool && !def.bots_only);
            let own = own.chain(launch.iter().map(|tool| &*tool.def));
            tools.extend(own.map(ToolDefinition::offered));
            let d = Arc::downgrade(self);
            let version = &buildinfo::get().version;
            let not_served = move |tool: &str| {
                let d = d.upgrade();
                d.map(|d| d.not_served(tool, &added)).unwrap_or_default()
            };
            Arc::new(Server::new(&DEFINITIONS.name, version, tools, not_served))
        });
        server.clone()
    }

    /// What a harness shows of attn's tools, for an agent that calls them with the credential.
    pub fn described_tools(&self, url: String, credential: String, is_chat: bool) -> AgentTools {
        AgentTools {
            url,
            credential,
            name: DEFINITIONS.name.clone(),
            description: DEFINITIONS.description.clone(),
            instructions: self.agent_instructions(is_chat),
        }
    }

    pub fn agent_instructions(&self, is_chat: bool) -> String {
        let on = self
            .settings_on(&DEFINITIONS.instruction_settings)
            .join(",");
        DEFINITIONS.instructions_for(&on, is_chat)
    }

    fn not_served(&self, tool: &str, added: &[String]) -> String {
        let offered = self.offered_tools(Audience::Agents);
        let Some(command) = offered.tools.get(tool).cloned() else {
            let served = [RECORD_TOOL, DO_TOOL, "ask", "tell"].into_iter();
            let served: Vec<_> = served.chain(added.iter().map(|name| &name[..])).collect();
            return format!(
                "attn serves {} and skill. attn_record and attn_do run a script of attn's commands; skill() prints what attn can do and skill({{command: \"seed\"}}) a family's functions.",
                served.join(", ")
            );
        };
        let runs_it = match command.effect == Effect::ACT {
            true => DO_TOOL,
            false => RECORD_TOOL,
        };
        let named = golang::quote(tool);
        format!(
            "attn's commands are functions of a script. Call {runs_it} with the script {tool}({{...}}); skill({{command: {named}}}) prints its arguments."
        )
    }

    /// Answers a call, and says what follows once the agent has the answer.
    async fn call_agent_tool(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: ToolCaller,
        launch: Vec<AgentTool>,
        name: &str,
        arguments: Raw,
        meta: Raw,
    ) -> (Answer, Vec<BoxFuture<()>>) {
        let (call, refusal) = self.agent_call(caller, launch, &meta).await;
        let call = Arc::new(call);
        let answer = match refusal {
            Some(refusal) => self.refused_call(&call, name, &refusal),
            None => match name {
                DO_TOOL => {
                    self.call_script(ctx, &call, name, Effect::ACT, &arguments)
                        .await
                }
                RECORD_TOOL => {
                    self.call_script(ctx, &call, name, Effect::RECORD, &arguments)
                        .await
                }
                _ => self.call_command(ctx, &call, name, arguments).await,
            },
        };
        let after = std::mem::take(&mut *call.after.lock());
        (answer, after)
    }

    async fn agent_call(
        &self,
        caller: ToolCaller,
        mut launch: Vec<AgentTool>,
        meta: &Raw,
    ) -> (AgentCall, Option<Refusal>) {
        let mut who = caller.who;
        let mut refusal = None;
        let mut caller = match caller.from {
            CalledFrom::Caller(caller) => caller,
            CalledFrom::ChatDriver {
                main_session_id,
                driver_file,
            } => {
                let (resolved_who, resolved_caller, resolved_refusal) = self
                    .resolve_chat_driver_actor(&main_session_id, &driver_file, meta)
                    .await;
                who = resolved_who;
                refusal = resolved_refusal;
                launch = if refusal.is_none() {
                    self.launch_tools(&resolved_caller.session).await
                } else {
                    Vec::new()
                };
                resolved_caller
            }
            CalledFrom::EachCall { server, subject } => {
                let sent = serde_json::from_str(meta.text()).unwrap_or_default();
                match server.caller_resolver() {
                    None => Caller::default(),
                    Some(resolver) => {
                        let known = resolver.identify_call(&subject, &sent).await;
                        who = known.who;
                        match known.refusal {
                            None => self.session_caller(&known.session).await,
                            Some(refused) => {
                                refusal = Some(Refusal {
                                    code: refused.code,
                                    message: refused.message,
                                    fix: refused.fix,
                                    arguments: false,
                                });
                                Caller::default()
                            }
                        }
                    }
                }
            }
        };
        if refusal.is_none() && caller.session.is_empty() {
            refusal = Some(Refusal {
                code: command::CODE_NO_SESSION.into(),
                message: format!("{who} is not showing a session"),
                ..Refusal::default()
            });
        }
        caller.through_tools = true;
        caller.launch_tools = launch.iter().map(AgentTool::taught).collect();
        let call = AgentCall {
            caller,
            who,
            launch,
            after: Mutex::default(),
            client_token: None,
        };
        (call, refusal)
    }

    pub fn refused_call(&self, call: &AgentCall, name: &str, refusal: &Refusal) -> Answer {
        self.log_agent_refusal(call, name, refusal);
        refused(refusal)
    }

    async fn call_script(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        call: &Arc<AgentCall>,
        name: &str,
        most: Effect,
        arguments: &Raw,
    ) -> Answer {
        static TAKES: LazyLock<Schema> = LazyLock::new(|| {
            schema(
                RECORD_TOOL,
                &DEFINITIONS.record.offered(RECORD_TOOL).input_schema,
            )
        });
        let script = match check_arguments(name, arguments, &TAKES) {
            Ok(arguments) => arguments["script"].as_str().unwrap_or_default().into(),
            Err(refusal) => return self.refused_call(call, name, &refusal),
        };
        let tool = ScriptTool {
            name: name.into(),
            most,
            external: false,
            offered: self.offered_tools(Audience::Agents),
        };
        self.run_agent_script(ctx, call, tool, script).await
    }

    async fn call_command(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        call: &AgentCall,
        name: &str,
        arguments: Raw,
    ) -> Answer {
        let launched = call.launch.iter().find(|tool| tool.def.name == name);
        let offered = self.offered_tools(Audience::Agents);
        let Some(tool) = launched.or_else(|| offered.tools.get(name)).cloned() else {
            let refusal = Refusal {
                code: command::CODE_NO_SUCH_COMMAND.into(),
                message: format!("{name} is turned off"),
                ..Refusal::default()
            };
            return self.refused_call(call, name, &refusal);
        };
        let ran = match tool.check(&arguments) {
            Err(refusal) => Err(refusal),
            Ok(()) => {
                let caller = call.caller.clone();
                let ran = self.run_agent_command(
                    ctx.clone(),
                    caller,
                    &tool.def.command,
                    arguments.text(),
                );
                ran.await.map_err(|refusal| tool.with_rules(refusal))
            }
        };
        self.log_agent_command(call, &tool.logged(&arguments), ran.as_ref().err());
        let mut then = match ran {
            Ok(then) => then,
            Err(refusal) => return refused(&refusal),
        };
        call.after.lock().extend(then.after.take());
        let mut answer = script_answer(&then);
        if !answer.json.is_empty() {
            answer.text = tool_json(&tool.answer(&then.result));
        }
        Answer {
            content: text(answer.text),
            is_error: false,
        }
    }

    pub fn log_agent_command(&self, call: &AgentCall, what: &str, refusal: Option<&Refusal>) {
        match refusal {
            Some(refusal) => self.log_agent_refusal(call, what, refusal),
            None => self.logf(&format!(
                "agent tools: {what} by {} (session {}): ok",
                call.who, call.caller.session
            )),
        }
    }

    pub fn log_agent_refusal(&self, call: &AgentCall, what: &str, refusal: &Refusal) {
        let message = tool_catalog().tool_text(&refusal.message);
        self.logf(&format!(
            "agent tools: {what} by {} (session {}): refused {}: {}",
            call.who,
            call.caller.session,
            refusal.code,
            cut_end(&message, LOGGED_TEXT_CHARS)
        ));
    }

    /// Runs a command where it belongs: here, or at the home.
    pub async fn run_agent_command(
        &self,
        ctx: CancelCtx,
        caller: Caller,
        name: &str,
        args: &str,
    ) -> Result<Then, Refusal> {
        if command::runs_here(name) == Some(false) && !self.enrollment_status().is_home() {
            return self.forward_command(&ctx, &caller, name, args).await;
        }
        self.catalog.run(ctx, caller, name, args).await
    }

    fn command_rules(&self, name: &str) -> Option<String> {
        self.offered_tools(Audience::Agents).rules(name)
    }
}
