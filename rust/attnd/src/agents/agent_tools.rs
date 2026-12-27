//! attn's tools, which an agent calls over HTTP with the rights of its session.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, LazyLock};
use std::time::Instant;

use attn_asks::reading;
use attn_foundation::command::{
    self, CODE_USAGE, Caller, GuideArgs, LaunchTool, Refusal, SkillArgs, Then,
};
use attn_foundation::{buildinfo, setting};
use attn_harness::harness::AgentTools;
use attn_harness::harness::{launch_carries_map, launch_says};
use attn_modules::catalog::{
    self, Catalog, Effect, Receipt, SearchArg, SearchDoc, SearchIndex, receipt_of,
};
use attn_network::answers::runs_after;
use attn_network::json::Raw;
use attn_network::mcpserver::{Annotations, Answer, Content, Schema, Server, Tool};
use attn_rt::golang::{self, duration_string};
use attn_rt::{BoxFuture, CancelCtx};
use attn_script::RESULT_TEXT;
use hyper::body::Incoming;
use hyper::header::{AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue, X_CONTENT_TYPE_OPTIONS};
use hyper::{Request, Response, StatusCode};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Map, Value, json};
use tokio::sync::oneshot;

use super::agent_credential::{CalledFrom, ToolCaller};
use super::agent_script::{cut_end, ledger_value, script_answer};
use crate::daemon::websocket::{HttpBody, answer};
use crate::daemon::{Daemon, Features};

pub const DO_TOOL: &str = "attn_do";
pub const RECORD_TOOL: &str = "attn_record";

/// Where the tools URL of a bot's own chat carries the bot_chat_shows that its agent starts with.
pub const SHOWS_OF_LAUNCH: &str = "shows";

const LOGGED_TEXT_CHARS: usize = 1_000; // The longest of 364 refusals in the agent tools' wire tests was 357.
const LOGGED_READ_CHARS: usize = 200; // The longest arguments of 10,906 reads agents ran on oma in a week were a seed_search query of 144 characters.

pub fn register(f: &mut Features) {
    f.http("/mcp", Daemon::serve_agent_tools);
    f.catalog("skill", |d, _, caller, args: SkillArgs| async move {
        reading::run_skill(&caller, &args, |name| d.command_rules(name))
    });
    f.catalog("guide", |_, _, _, args: GuideArgs| async move {
        reading::run_guide(&args)
    });
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ToolDefinition {
    pub command: String,
    pub name: String,
    pub title: String,
    pub description: String,
    /// Whether it is a tool of its own, and not only a function of a script.
    tool: bool,
    pub signature: String,
    effect: Effect,
    input_schema: Raw,
    /// The type of each argument by its name, which ends with a question mark when it is optional.
    pub args: BTreeMap<String, Value>,
    /// The type of what it answers.
    pub result: Option<Value>,
    setting: String,
    receipt: Vec<String>,
    pub picture: String,
    /// What the tools URL of a launch must say for its agent to be offered it.
    only_with: BTreeMap<String, String>,
}

#[derive(Default, Deserialize)]
struct ScriptToolDefinition {
    title: String,
    description: String,
    script: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ToolCatalog {
    name: String,
    description: String,
    /// By the settings that are on, of those in `instruction_settings`.
    instructions: HashMap<String, String>,
    instruction_settings: Vec<String>,
    #[serde(rename = "do")]
    act: ScriptToolDefinition,
    record: ScriptToolDefinition,
    tools: Vec<ToolDefinition>,
}

static DEFINITIONS: LazyLock<ToolCatalog> = LazyLock::new(|| {
    let generated = include_str!("../../../../internal/daemon/agent_tools_generated.json");
    serde_json::from_str(generated).expect("the generated definitions of the tools are valid")
});

static CATALOG: LazyLock<Catalog> =
    LazyLock::new(|| catalog::builtin().expect("the built-in catalog is valid"));

pub fn tool_catalog() -> &'static Catalog {
    &CATALOG
}

/// A command as the agents' tools and scripts run it.
#[derive(Clone)]
pub struct AgentTool {
    pub def: Arc<ToolDefinition>,
    pub effect: Effect,
    pub input: Arc<Schema>,
    pub receipt: Arc<Receipt>,
}

/// The commands that the settings now offer.
pub struct OfferedTools {
    pub tools: HashMap<String, AgentTool>,
    pub names: Vec<String>,
    pub search: SearchIndex,
}

#[derive(Default)]
pub struct AgentToolServers {
    /// By the names of the launch tools that a server offers beside the tools of every agent.
    servers: Mutex<HashMap<String, Arc<Server>>>,
    offered: Mutex<HashMap<String, Arc<OfferedTools>>>,
}

/// One call of a tool: who makes it, and what follows once the agent has its answer.
pub struct AgentCall {
    pub caller: Caller,
    pub who: String,
    /// The tools that not every launch is offered and the caller's is.
    launch: Vec<AgentTool>,
    pub after: Mutex<Vec<BoxFuture<()>>>,
}

static LAUNCH_TOOLS: LazyLock<Vec<AgentTool>> = LazyLock::new(|| {
    let tools = DEFINITIONS.tools.iter();
    let tools = tools.filter(|def| !def.only_with.is_empty());
    tools.cloned().map(AgentTool::new).collect()
});

fn schema(tool: &str, input: &Raw) -> Schema {
    Schema::parse(input).unwrap_or_else(|err| panic!("{tool}: input schema: {err}"))
}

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

    fn search_args(&self) -> Vec<SearchArg> {
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Items {
            r#type: String,
        }
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Property {
            r#type: String,
            description: String,
            r#enum: Vec<String>,
            items: Items,
        }
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Input {
            properties: HashMap<String, Property>,
            required: Vec<String>,
        }
        let mut input: Input = self.input_schema.read().unwrap_or_default();
        let command = tool_catalog().command(&self.command);
        let args = command.iter().flat_map(|command| &command.args);
        args.filter_map(|arg| {
            let taken = input.properties.remove(&arg.name)?;
            let type_name = match &taken.items.r#type[..] {
                "" => taken.r#type,
                items => format!("{} of {items}", taken.r#type),
            };
            Some(SearchArg {
                name: arg.name.clone(),
                type_name,
                required: input.required.contains(&arg.name),
                values: taken.r#enum,
                doc: taken.description,
            })
        })
        .collect()
    }

    fn full_rules(&self) -> String {
        format!("{}\n\n{}", self.rules(), self.description)
    }

    /// How the command is called, with a line for each argument.
    pub fn rules(&self) -> String {
        let mut rules = self.signature.clone();
        for arg in self.search_args() {
            rules += &format!("\n- {}: {}", arg.name, arg.type_name);
            if !arg.values.is_empty() {
                rules += &format!(", one of {}", arg.values.join(", "));
            }
            if !arg.doc.is_empty() {
                rules += &format!(". {}", arg.doc);
            }
        }
        rules
    }
}

impl ScriptToolDefinition {
    fn offered(&self, name: &str) -> Tool {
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

fn claude_code_meta() -> std::collections::BTreeMap<String, Value> {
    [
        ("anthropic/alwaysLoad".into(), json!(true)),
        ("anthropic/maxResultSizeChars".into(), json!(RESULT_TEXT)),
    ]
    .into()
}

impl OfferedTools {
    fn new(on: impl Fn(&str) -> bool) -> OfferedTools {
        let mut tools = HashMap::new();
        let mut names = Vec::new();
        let mut docs = Vec::new();
        let offered = DEFINITIONS.tools.iter();
        let offered = offered.filter(|def| def.only_with.is_empty());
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

    pub fn changes(&self) -> bool {
        self.effect != Effect::READ
    }

    /// The part of a result that the command's receipt keeps.
    pub fn answer(&self, result: &RawValue) -> Box<RawValue> {
        if self.receipt.whole() {
            return result.to_owned();
        }
        let whole = serde_json::from_str(result.get()).unwrap_or_default();
        serde_json::value::to_raw_value(&self.receipt.of(whole)).unwrap_or_default()
    }

    /// A refusal of how the command was called, with the rules for calling it.
    pub fn with_rules(&self, refusal: Refusal) -> Refusal {
        if refusal.code != CODE_USAGE {
            return refusal;
        }
        Refusal {
            fix: format!("{}\n{}", refusal.fix, self.def.rules())
                .trim()
                .into(),
            ..refusal
        }
    }

    pub fn check(&self, args: &Raw) -> Result<(), Refusal> {
        match check_arguments(&self.def.name, args, &self.input) {
            Ok(_) => Ok(()),
            Err(refusal) => Err(self.with_rules(refusal)),
        }
    }

    pub fn logged(&self, args: &Raw) -> String {
        match self.changes() {
            true => self.def.name.clone(),
            false => logged_read(&self.def.name, args.text()),
        }
    }
}

pub fn logged_read(name: &str, args: &str) -> String {
    format!("{name} {}", ledger_value(args, LOGGED_READ_CHARS))
}

pub fn tool_json(answer: &impl serde::Serialize) -> String {
    golang::json_unescaped(answer).unwrap_or_default()
}

pub fn check_arguments(name: &str, raw: &Raw, schema: &Schema) -> Result<Value, Refusal> {
    let refuse = |message: String| Refusal {
        code: CODE_USAGE.into(),
        message,
        fix: format!("Call {name} with only the arguments it takes, and every one it requires."),
        arguments: true,
    };
    let args = match raw.text().trim() {
        "" | "null" => Value::Object(Map::new()),
        text => match serde_json::from_str(text) {
            Ok(args @ Value::Object(_)) => args,
            Ok(other) => {
                let kind = match other {
                    Value::Array(_) => "array",
                    Value::String(_) => "string",
                    Value::Bool(_) => "bool",
                    _ => "number",
                };
                return Err(refuse(format!(
                    "arguments must be a JSON object: json: cannot unmarshal {kind} into Go value of type map[string]interface {{}}"
                )));
            }
            Err(err) => return Err(refuse(format!("arguments must be a JSON object: {err}"))),
        },
    };
    schema.validate(&args).map_err(refuse)?;
    Ok(args)
}

pub fn refusal_text(refusal: &Refusal) -> String {
    let catalog = tool_catalog();
    let mut text = format!("{}: {}", refusal.code, catalog.tool_text(&refusal.message));
    if !refusal.fix.is_empty() {
        text += &format!("\nFix: {}", catalog.tool_text(&refusal.fix));
    }
    text
}

fn text(text: String) -> Vec<Content> {
    vec![Content::Text { text }]
}

fn refused(refusal: &Refusal) -> Answer {
    Answer {
        content: text(refusal_text(refusal)),
        is_error: true,
    }
}

/// The token of a request that carries one.
fn bearer(headers: &HeaderMap) -> Option<String> {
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

impl Daemon {
    /// The call goes on to its end when the agent hangs up, with its context cancelled, so what a command changed is still logged and followed up.
    async fn serve_agent_tools(self: Arc<Self>, request: Request<Incoming>) -> Response<HttpBody> {
        let (ctx, _connected) = self.life.ctx().with_cancel();
        let (served, waiting) = oneshot::channel();
        let d = self.clone();
        let running = self.life.go("agent tools", async move {
            let answered = d.answer_agent_tools(ctx, request).await;
            let _ = served.send(answered);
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
        let (who, session) = (
            caller.who.clone(),
            match &caller.from {
                CalledFrom::Caller(caller) => caller.session.clone(),
                CalledFrom::EachCall { .. } => String::new(),
            },
        );
        let query = request.uri().query().unwrap_or_default();
        let carries_map = launch_carries_map(query);
        let launch = self.launch_tools(query, &session).await;
        let server = self.agent_tool_server(&launch);
        #[expect(clippy::disallowed_methods, reason = "it times a request, for the log")]
        let started = Instant::now();
        let mut after = Vec::new();
        let instructions = || match carries_map {
            true => String::new(),
            false => self.agent_instructions(),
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

    pub fn offered_tools(&self) -> Arc<OfferedTools> {
        static SETTINGS: LazyLock<Vec<String>> = LazyLock::new(|| tool_catalog().tool_settings());
        let on = self.settings_on(&SETTINGS);
        let key = on.join(",");
        if let Some(held) = self.agents.tools.offered.lock().get(&key) {
            return held.clone();
        }
        let built = Arc::new(OfferedTools::new(|key| on.iter().any(|on| on == key)));
        let mut offered = self.agents.tools.offered.lock();
        offered.entry(key).or_insert(built).clone()
    }

    fn settings_on(&self, keys: &[String]) -> Vec<String> {
        let on = |key: &&String| {
            setting::lookup(key).is_some_and(|setting| setting::parse_bool(&self.setting(setting)))
        };
        keys.iter().filter(on).cloned().collect()
    }

    /// The tools that the agent of a request is offered because of what its launch put in the tools URL.
    async fn launch_tools(&self, query: &str, session: &str) -> Vec<AgentTool> {
        let shows = launch_says(query, SHOWS_OF_LAUNCH);
        let of_bot = shows.is_some() && self.bot_of_session(session).await.is_some();
        let says = |key: &str| match key {
            SHOWS_OF_LAUNCH if !of_bot => None,
            _ => launch_says(query, key),
        };
        let offered = LAUNCH_TOOLS.iter().filter(|tool| {
            let mut wants = tool.def.only_with.iter();
            wants.all(|(key, value)| says(key).unwrap_or_default() == *value)
        });
        offered.cloned().collect()
    }

    fn agent_tool_server(self: &Arc<Self>, launch: &[AgentTool]) -> Arc<Server> {
        let added: Vec<_> = launch.iter().map(|tool| tool.def.name.clone()).collect();
        let mut servers = self.agents.tools.servers.lock();
        let server = servers.entry(added.join(",")).or_insert_with(|| {
            let mut tools = vec![
                DEFINITIONS.record.offered(RECORD_TOOL),
                DEFINITIONS.act.offered(DO_TOOL),
            ];
            let own = DEFINITIONS.tools.iter();
            let own = own.filter(|def| def.tool && def.only_with.is_empty());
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
    pub fn described_tools(&self, url: String, credential: String) -> AgentTools {
        AgentTools {
            url,
            credential,
            name: DEFINITIONS.name.clone(),
            description: DEFINITIONS.description.clone(),
            instructions: self.agent_instructions(),
        }
    }

    pub fn agent_instructions(&self) -> String {
        let on = self
            .settings_on(&DEFINITIONS.instruction_settings)
            .join(",");
        let instructions = DEFINITIONS.instructions.get(&on);
        instructions.cloned().unwrap_or_default()
    }

    fn not_served(&self, tool: &str, added: &[String]) -> String {
        let Some(command) = self.offered_tools().tools.get(tool).cloned() else {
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
        launch: Vec<AgentTool>,
        meta: &Raw,
    ) -> (AgentCall, Option<Refusal>) {
        let mut who = caller.who;
        let mut refusal = None;
        let mut caller = match caller.from {
            CalledFrom::Caller(caller) => caller,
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
        };
        (call, refusal)
    }

    fn refused_call(&self, call: &AgentCall, name: &str, refusal: &Refusal) -> Answer {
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
        self.run_agent_script(ctx, call, name, most, script).await
    }

    async fn call_command(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        call: &AgentCall,
        name: &str,
        arguments: Raw,
    ) -> Answer {
        let launched = call.launch.iter().find(|tool| tool.def.name == name);
        let everyones = || self.offered_tools().tools.get(name).cloned();
        let Some(tool) = launched.cloned().or_else(everyones) else {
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

    /// The rules of a command, or a line for each command of a family.
    fn command_rules(&self, name: &str) -> Option<String> {
        let name = name.replace([' ', '-'], "_");
        let name = name.strip_prefix("attn_").unwrap_or(&name);
        let family = format!("{name}_");
        let offered = self.offered_tools();
        let (mut parts, mut lines) = (Vec::new(), Vec::new());
        for offered_name in &offered.names {
            let def = &offered.tools[offered_name].def;
            if def.name == name {
                parts.push(def.full_rules());
            }
            if def.name.starts_with(&family) {
                lines.push(format!("{}: {}", def.signature, def.title));
            }
        }
        if !lines.is_empty() {
            parts.push(lines.join("\n"));
        }
        (!parts.is_empty()).then(|| parts.join("\n\n"))
    }
}
