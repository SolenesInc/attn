//! attn's tools for paired programs outside attn, which run commands within the one profile that they were paired with.

use std::net::SocketAddr;
use std::sync::{Arc, LazyLock, OnceLock};
use std::time::{Duration, Instant};

use attn_foundation::buildinfo;
use attn_foundation::command::{
    CODE_LIST_AND_REFERENCE, CODE_NO_SUCH_COMMAND, CODE_NO_SUCH_REFERENCE, CODE_NOT_ALLOWED,
    Caller, Client, Refusal, SkillArgs, Then, as_refusal, refuse, usage,
};
use attn_foundation::setting::EXTERNAL_MCP_ENABLED;
use attn_modules::catalog::Effect;
use attn_network::json::Raw;
use attn_network::mcpserver::{Annotations, Answer, Schema, Server, Tool, read_whole};
use attn_rt::golang::{self, duration_string, quote};
use attn_rt::{BoxFuture, CancelCtx};
use attn_store::CLIENT_KIND_MCP;
use hyper::body::Incoming;
use hyper::header::{HeaderValue, ORIGIN, WWW_AUTHENTICATE};
use hyper::{Method, Request, Response, StatusCode};
use parking_lot::Mutex;

use super::agent_script::ScriptTool;
use super::agent_tools::{
    AgentCall, Audience, DEFINITIONS, DO_TOOL, OfferedTools, ScriptToolDefinition, bearer,
    check_arguments, claude_code_meta, refused, schema, text,
};
use crate::daemon::websocket::{HttpBody, http_error};
use crate::daemon::{Daemon, Features};
use crate::phones::token_hash;

pub const PATH: &str = "/v1/mcp";

const READ_TOOL: &str = "attn_read";
const SKILL_TOOL: &str = "skill";
const REVOKED: &str = "invalid or revoked client token";
const SPEAKS_AS_USER: &str = "The agents you message, answer or delegate to read your words as the user's own, approvals included, and attn does not tell them that you wrote them. Say only what the user told you or clearly wants. Before you approve something risky or hard to undo, such as a force-push, a deletion or a deployment, ask the user unless they already decided it.";
const TOOLS_SERVED: &str = "This server serves three tools: `attn_read` (read-only JavaScript scripts), `attn_do` (JavaScript scripts that may read, record, and act), and `skill` (allowed command map and per-command rules). Use `search(\"...\")` inside a script or `skill()` to discover allowed commands.";

#[derive(Default)]
pub struct ExternalServer(OnceLock<Server>);

pub fn register(f: &mut Features) {
    f.http(PATH, Daemon::serve_external_mcp);
}

fn instructions() -> String {
    format!(
        "You speak for the user who paired you with attn, in the one profile they paired you with. {SPEAKS_AS_USER}\n\n{TOOLS_SERVED}"
    )
}

fn unauthorized(why: &str) -> Response<HttpBody> {
    let mut response = http_error(StatusCode::UNAUTHORIZED, why);
    let bearer = HeaderValue::from_static("Bearer");
    response.headers_mut().insert(WWW_AUTHENTICATE, bearer);
    response
}

fn comes_from_this_machine(request: &Request<Incoming>) -> bool {
    let peer = request.extensions().get::<SocketAddr>();
    peer.is_some_and(|peer| peer.ip().to_canonical().is_loopback())
}

impl OfferedTools {
    fn command_map(&self) -> String {
        let mut names: Vec<&String> = self.names.iter().collect();
        names.sort();
        let lines = names.into_iter().map(|name| {
            let def = &self.tools[name].def;
            format!(
                "- {} ({}): {}\n",
                def.signature,
                def.effect().as_str(),
                def.title
            )
        });
        let heading = "Commands available to external clients (within your bound profile):\n";
        std::iter::once(heading.to_string()).chain(lines).collect()
    }

    /// What `skill` answers a client, which has no references to read.
    pub fn external_skill(&self, raw: &Raw) -> Result<Then, Refusal> {
        let args = check_arguments(SKILL_TOOL, raw, &self.tools[SKILL_TOOL].input)?;
        let args: SkillArgs = serde_json::from_value(args).unwrap_or_default();
        let (reference, name) = (args.reference.trim(), args.command.trim());
        let answer = if !name.is_empty() {
            if args.list || !reference.is_empty() {
                return Err(usage("pass one of {reference}, {list} and {command}"));
            }
            self.rules(name).ok_or_else(|| {
                let unknown = format!(
                    "{name} is not a command or a family of commands available to external clients"
                );
                refuse(CODE_NO_SUCH_COMMAND, unknown)
            })?
        } else if args.list && !reference.is_empty() {
            let both = "{list} and {reference} are mutually exclusive; pass one";
            return Err(refuse(CODE_LIST_AND_REFERENCE, both));
        } else if args.list {
            "no bundled references are available to external clients\n".into()
        } else if !reference.is_empty() {
            let missing = format!(
                "no bundled reference {} is available to external clients",
                quote(reference)
            );
            return Err(refuse(CODE_NO_SUCH_REFERENCE, missing));
        } else {
            self.command_map()
        };
        Then::answer(&answer).map_err(|err| as_refusal(&*err))
    }
}

impl Daemon {
    async fn serve_external_mcp(self: Arc<Self>, request: Request<Incoming>) -> Response<HttpBody> {
        if !comes_from_this_machine(&request) {
            let why = "external MCP accepts only loopback connections";
            return http_error(StatusCode::FORBIDDEN, why);
        }
        let d = self.clone();
        self.serve_to_end("external mcp", |ctx| async move {
            let answered = d.answer_external_mcp(ctx, request).await;
            answered.unwrap_or_else(|refused| refused)
        })
        .await
    }

    #[allow(clippy::result_large_err)]
    fn external_mcp_is_served(&self) -> Result<(), Response<HttpBody>> {
        if !self.on(&EXTERNAL_MCP_ENABLED) {
            let why = "external MCP is disabled";
            return Err(http_error(StatusCode::NOT_FOUND, why));
        }
        if !self.enrollment_status().is_home() {
            let why = "external MCP is only served on the home daemon";
            return Err(http_error(StatusCode::FORBIDDEN, why));
        }
        Ok(())
    }

    async fn answer_external_mcp(
        self: &Arc<Self>,
        ctx: CancelCtx,
        request: Request<Incoming>,
    ) -> Result<Response<HttpBody>, Response<HttpBody>> {
        self.external_mcp_is_served()?;
        if request
            .headers()
            .get(ORIGIN)
            .is_some_and(|origin| !origin.is_empty())
        {
            let why = "Origin header is not allowed";
            return Err(http_error(StatusCode::FORBIDDEN, why));
        }
        let (method, path) = (request.method().clone(), request.uri().path().to_string());
        let call = match self.external_call(&request).await {
            Ok(call) => Arc::new(call),
            Err((status, why)) => {
                self.logf(&format!("external mcp: {method} {path} refused: {why}"));
                return Err(match status {
                    StatusCode::UNAUTHORIZED => unauthorized(why),
                    status => http_error(status, why),
                });
            }
        };
        let request = match read_whole(request).await {
            Ok(request) => request,
            Err(refused) => return Err(self.answered_call(refused, Vec::new())),
        };
        if method == Method::POST {
            self.external_mcp_is_served()?;
            if !self.call_is_live(&call).await {
                return Err(unauthorized(REVOKED));
            }
        }
        let started = Instant::now();
        let (ctx, calling) = (&ctx, &call);
        let run = |tool: String, arguments, _| async move {
            self.call_external_tool(ctx, calling, &tool, arguments)
                .await
        };
        let server = self.external_mcp_server();
        let served = server.serve(request, instructions, run).await;
        if ["initialize", "tools/list"].contains(&&served.method[..]) {
            let took = golang::round(started.elapsed(), Duration::from_micros(1));
            self.logf(&format!(
                "external mcp: {} for {} in {}",
                served.method,
                call.who,
                duration_string(took)
            ));
        }
        let after: Vec<BoxFuture<()>> = std::mem::take(&mut *call.after.lock());
        Ok(self.answered_call(served, after))
    }

    async fn external_call(
        &self,
        request: &Request<Incoming>,
    ) -> Result<AgentCall, (StatusCode, &'static str)> {
        let token = bearer(request.headers());
        let token = token.ok_or((StatusCode::UNAUTHORIZED, "no bearer token"))?;
        let hash = token_hash(&token);
        let used = self
            .store
            .use_client(&hash, CLIENT_KIND_MCP, self.clock.wall())
            .await
            .map_err(|err| {
                self.logf(&format!("external mcp: token lookup: {err}"));
                let why = "could not verify client token";
                (StatusCode::INTERNAL_SERVER_ERROR, why)
            })?;
        let client = used.ok_or((StatusCode::UNAUTHORIZED, REVOKED))?;
        if client.profile_id.is_empty() {
            return Err((StatusCode::UNAUTHORIZED, "client has no bound profile"));
        }
        Ok(AgentCall {
            who: format!("client {} ({})", client.name, client.id),
            caller: Caller {
                profile: client.profile_id,
                client: Some(Client {
                    id: client.id,
                    name: client.name,
                }),
                through_tools: true,
                ..Caller::default()
            },
            after: Mutex::default(),
            client_token: Some(hash),
        })
    }

    /// Whether the call still has its rights. Only a client's can end while it runs.
    pub async fn call_is_live(&self, call: &AgentCall) -> bool {
        let Some(token) = &call.client_token else {
            return true;
        };
        if !self.on(&EXTERNAL_MCP_ENABLED) {
            return false;
        }
        let live = self.store.client_token_live(token, CLIENT_KIND_MCP).await;
        live.unwrap_or_else(|err| {
            self.logf(&format!("external mcp: token recheck: {err}"));
            false
        })
    }

    fn external_mcp_server(self: &Arc<Self>) -> &Server {
        self.agents.external.0.get_or_init(|| {
            let mut read = DEFINITIONS.read.offered(READ_TOOL);
            read.annotations = Some(Annotations {
                title: read.title.clone(),
                read_only_hint: true,
            });
            let act = ScriptToolDefinition {
                title: "Run attn commands (external MCP)".into(),
                description: format!(
                    "Runs a JavaScript script of attn commands allowed for external clients within the client's bound profile, including reads, records, and actions. Use `search(\"...\")` to discover allowed commands, or `skill({{command: \"...\"}})` to read a command's rules.\n\n{SPEAKS_AS_USER}"
                ),
                script: "the script, in JavaScript".into(),
            };
            let title = "List external MCP commands and rules";
            let offered = self.offered_tools(Audience::Clients);
            let skill = Tool {
                name: SKILL_TOOL.into(),
                title: title.into(),
                description: "Prints the map of commands available to this external client. Pass `command` to print one allowed command's signature and rules, or a family's signatures.".into(),
                input_schema: offered.tools[SKILL_TOOL].def.input_schema().clone(),
                annotations: Some(Annotations {
                    title: title.into(),
                    read_only_hint: true,
                }),
                meta: claude_code_meta(),
            };
            let d = Arc::downgrade(self);
            Server::new(
                &format!("{}-external", DEFINITIONS.name),
                &buildinfo::get().version,
                vec![read, act.offered(DO_TOOL), skill],
                move |tool| {
                    let d = d.upgrade();
                    d.map(|d| d.not_served_to_clients(tool)).unwrap_or_default()
                },
            )
        })
    }

    fn not_served_to_clients(&self, tool: &str) -> String {
        let offered = self.offered_tools(Audience::Clients);
        let Some(command) = offered.tools.get(tool) else {
            return "attn's external MCP server serves attn_read, attn_do and skill. attn_read runs read-only scripts, attn_do runs scripts that may change state, and skill() prints the allowed commands.".into();
        };
        let runs_it = match *command.def.effect() == Effect::READ {
            true => READ_TOOL,
            false => DO_TOOL,
        };
        let named = quote(tool);
        format!(
            "attn's commands are functions of a script. Call {runs_it} with the script {tool}({{...}}); skill({{command: {named}}}) prints its arguments."
        )
    }

    async fn call_external_tool(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        call: &Arc<AgentCall>,
        name: &str,
        arguments: Raw,
    ) -> Answer {
        static TAKES: LazyLock<Schema> =
            LazyLock::new(|| schema(READ_TOOL, &DEFINITIONS.read.offered(READ_TOOL).input_schema));
        let offered = self.offered_tools(Audience::Clients);
        let most = match name {
            READ_TOOL => Effect::READ,
            DO_TOOL => Effect::ACT,
            SKILL_TOOL => {
                let said = offered.external_skill(&arguments);
                self.log_agent_command(call, SKILL_TOOL, said.as_ref().err());
                return match said {
                    Ok(said) => Answer {
                        content: text(said.text().unwrap_or_default()),
                        is_error: false,
                    },
                    Err(refusal) => refused(&refusal),
                };
            }
            _ => {
                let why = format!("{} is not available on {PATH}", quote(name));
                return self.refused_call(call, name, &refuse(CODE_NOT_ALLOWED, why));
            }
        };
        let script = match check_arguments(name, &arguments, &TAKES) {
            Ok(arguments) => arguments["script"].as_str().unwrap_or_default().into(),
            Err(refusal) => return self.refused_call(call, name, &refusal),
        };
        let tool = ScriptTool {
            name: name.into(),
            most,
            external: true,
            offered,
        };
        self.run_agent_script(ctx, call, tool, script).await
    }
}
