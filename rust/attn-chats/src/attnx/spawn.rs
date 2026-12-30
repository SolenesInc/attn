use std::collections::BTreeMap;

use attn_foundation::launchenv::{self, Agent};
use attn_harness::Error;
use attn_harness::chatlog::{Applied, Desired};
use attn_harness::harness::chat_anchor;
use attn_rt::golang::filepath;
use attn_rt::{CancelCtx, files, golang};
use serde::Serialize;

use super::items::{CODEMODE, EVERY_TOOL, FILE_TOOLS, STOP_TOOL};
use super::keys::only_from_attn;
use super::mapper::Mapper;
use super::state::{Config, Saved};
use super::wire::{Command, ModelRef, PROTOCOL_VERSION, Setup};
use crate::chat::{Reach, Spawn, Spawning, Tools};

pub(super) const MCP_SERVERS_ENV: &str = "ATTNX_MCP_SERVERS";

#[derive(Default, Serialize)]
struct McpServer {
    #[serde(skip_serializing_if = "String::is_empty")]
    url: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    headers: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    command: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    args: Vec<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    env: BTreeMap<String, String>,
}

impl From<Reach> for McpServer {
    fn from(reach: Reach) -> McpServer {
        match reach {
            Reach::Url {
                url,
                expanded_headers,
                ..
            } => McpServer {
                url,
                headers: expanded_headers,
                ..McpServer::default()
            },
            Reach::Command {
                command,
                args,
                expanded_env,
                ..
            } => McpServer {
                command,
                args,
                env: expanded_env,
                ..McpServer::default()
            },
        }
    }
}

/// The servers as attnx reads them from its environment. None when there is none.
fn mcp_servers(tools: Tools) -> Result<Option<String>, Error> {
    let plugins = tools.plugins.into_iter();
    let plugins = plugins.map(|server| (server.name, McpServer::from(server.reach)));
    let mut servers: BTreeMap<String, McpServer> = plugins.collect();
    if let Some(attn) = tools.attn {
        let bearer = format!("Bearer {}", attn.credential);
        let server = McpServer {
            url: attn.url,
            headers: BTreeMap::from([("Authorization".into(), bearer)]),
            ..McpServer::default()
        };
        servers.insert(attn.name, server);
    }
    match servers.is_empty() {
        true => Ok(None),
        false => Ok(Some(golang::json(&servers)?)),
    }
}

impl Mapper {
    pub(super) async fn start(
        &mut self,
        ctx: &CancelCtx,
        spawning: Spawning,
    ) -> Result<Spawn, Error> {
        let (chat, attnx) = (&self.main.chat, &self.attnx);
        let head = chat.log().head().await?;
        let raw = chat.log().state().await?;
        let mut state = Saved::decode(&raw)?;
        let has_session = head.open_from.is_none() && !head.agent_session.is_empty();
        state.stream.given_up |= has_session && raw.is_empty();
        match (&head.open_from, &head.agent_session[..]) {
            (Some(from), _) => state.session.clone_from(&from.session),
            (None, "") => {
                state = Saved {
                    session: spawning.agent.clone(),
                    ..Saved::default()
                };
            }
            (None, session) => state.session = session.into(),
        }
        state.dir.clone_from(&spawning.dir);
        (state.opened, state.refused, state.stream.running) = (false, false, false);
        let executable = attnx.executable().await?;
        let tools = chat.tools().await;
        let harness = attnx.def.id().clone();
        let permission_mode = if head.applied.harness.is_empty() || head.applied.harness == harness
        {
            head.applied.permission_mode.clone()
        } else {
            String::new()
        };
        let applied = Applied {
            agent: spawning.agent,
            harness,
            tools_hash: spawning.desired.tools_hash.clone(),
            desired_gen: spawning.desired_gen,
            instructed: true,
            instructions_in_session: true,
            permission_mode,
            ..Applied::default()
        };
        let (setup, applied) = self
            .setup(&spawning.desired, &tools, &spawning.dir, applied)
            .await?;
        let keys = attnx.keys(ctx, &applied.model).await?;
        (state.keys, state.release) = (keys.of, attnx.program.kept().await);
        let env = self.env(keys.env, tools).await?;
        let folder = chat.folder();
        files::run(move |fs| filepath::mkdir_all(fs, &folder, 0o700)).await?;
        let mut config = Config::at(&head);
        self.main.sync(&state.session, head.position).await?;
        state.stream.stopping |= self.main.turn.stopped;
        config.stream.stop_on_open |= state.stream.given_up;
        let open = Command::Open {
            protocol: PROTOCOL_VERSION,
            conversation: config.stream.conversation,
            after: config.stream.after,
            fork: head.open_from.is_some(),
            setup,
        };
        let mut out = vec![open.encode()];
        if !config.needs_conversations(&head) {
            out.extend(self.main.sent_again(&state.stream, &config.stream).await?);
        }
        let database = format!("{}.db", state.session);
        let database = filepath::join(&[&self.main.chat.folder(), &database]);
        let args = ["serve", "--stdio", "--session", &database];
        Ok(Spawn {
            argv: [vec![executable], args.map(String::from).into()].concat(),
            env,
            dir: spawning.dir,
            out,
            state: Some(state.encode()?),
            applied: Some(applied),
        })
    }

    async fn env(&self, mut own: Vec<String>, tools: Tools) -> Result<Vec<String>, Error> {
        if let Some(servers) = mcp_servers(tools)? {
            own.push(format!("{MCP_SERVERS_ENV}={servers}"));
        }
        let host = &self.attnx.host;
        let in_attn = Agent {
            name: self.attnx.def.id().clone(),
            caller: chat_anchor(self.main.chat.id()).to_string(),
            attn: files::outside(launchenv::active_attn_executable).await,
            routing: host.spawn_routing_env(),
            own,
        };
        let login = host.login_env().await;
        Ok(in_attn.env(&launchenv::without(&login, &only_from_attn())))
    }

    /// What the agent is to run with, and what the chat then knows of it.
    pub(super) async fn setup(
        &self,
        desired: &Desired,
        tools: &Tools,
        dir: &str,
        applied: Applied,
    ) -> Result<(Setup, Applied), Error> {
        let def = &self.attnx.def;
        let sessions = self.attnx.host.sessions();
        let has_attn = tools.attn.is_some();
        let (text, version) = sessions
            .instructions(self.main.chat.id(), has_attn, &tools.launch_map)
            .await;
        let mode = def.permission_mode(&desired.permission_mode);
        let mut applied = Applied {
            instructions_version: version,
            agent_mode: def.modes.get(mode).copied().unwrap_or_default().into(),
            model: String::new(),
            effort: String::new(),
            ..applied
        };
        let free_tools = match applied.agent_mode == EVERY_TOOL {
            true => vec![EVERY_TOOL.into()],
            false => {
                let own = FILE_TOOLS.into_iter().chain([CODEMODE, STOP_TOOL]);
                own.map(String::from).chain(def.approved_tools()).collect()
            }
        };
        let mut setup = Setup {
            cwd: dir.into(),
            instructions: text,
            free_tools,
            ..Setup::default()
        };
        if desired.harness == *def.id() && !desired.model.is_unknown() {
            let Some(model) = ModelRef::of(desired.model.id()) else {
                let named = desired.model.id();
                return Err(
                    format!("a model of attnx is named provider/model, not {named}").into(),
                );
            };
            setup.model = Some(model);
            setup.effort.clone_from(&desired.effort);
            applied.model = desired.model.id().into();
            applied.effort.clone_from(&desired.effort);
        }
        Ok((setup, applied))
    }
}
