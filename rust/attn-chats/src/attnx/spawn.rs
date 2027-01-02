use std::collections::BTreeMap;

use attn_foundation::launchenv::{self, Agent};
use attn_harness::Error;
use attn_harness::chatlog::{Applied, Desired};
use attn_harness::harness::{BOT_CHAT_TOOLS, BOT_TOOLS, chat_anchor};
use attn_rt::golang::filepath;
use attn_rt::{CancelCtx, files, golang};
use serde::Serialize;

use super::items::{CODEMODE, EVERY_TOOL, FILE_TOOLS, STOP_TOOL};
use super::keys::only_from_attn;
use super::mapper::Mapper;
use super::state::{Config, IN_SERVER, Saved, is_in_server};
use super::wire::{Command, FIRST_CONVERSATION, ModelRef, PROTOCOL_VERSION, Setup};
use crate::chat::{Reach, Spawn, Spawning, Tools};

pub(super) const MCP_SERVERS_ENV: &str = "ATTNX_MCP_SERVERS";

#[derive(Default, Serialize)]
pub(super) struct McpServer {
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
    /// Whether each call says which chat it is from.
    #[serde(rename = "attn", skip_serializing_if = "std::ops::Not::not")]
    names_its_caller: bool,
    /// The tools that only the chats see whose setup names them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    withheld: Vec<&'static str>,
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

/// The servers of the tools by name. Those of attn hear from a server of many chats whose call each one is.
pub(super) fn mcp_servers(tools: Tools, in_server: bool) -> BTreeMap<String, McpServer> {
    let plugins = tools.plugins.into_iter();
    let plugins = plugins.map(|server| (server.name, McpServer::from(server.reach)));
    let mut servers: BTreeMap<String, McpServer> = plugins.collect();
    if let Some(attn) = tools.attn {
        let bearer = format!("Bearer {}", attn.credential);
        let server = McpServer {
            url: attn.url,
            headers: BTreeMap::from([("Authorization".into(), bearer)]),
            names_its_caller: in_server,
            withheld: match in_server {
                true => [&BOT_TOOLS[..], &BOT_CHAT_TOOLS].concat(),
                false => Vec::new(),
            },
            ..McpServer::default()
        };
        servers.insert(attn.name, server);
    }
    servers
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
        let known = match &head.open_from {
            Some(from) => &from.session,
            None => &head.agent_session,
        };
        let is_lost = !known.is_empty() && is_in_server(known) != spawning.in_server;
        let lost_session = if is_lost {
            known.clone()
        } else {
            String::new()
        };
        let mut config = Config::at(&head);
        if known.is_empty() || is_lost {
            let session = match spawning.in_server {
                true => [IN_SERVER, &spawning.agent].concat(),
                false => spawning.agent.clone(),
            };
            state = Saved {
                session,
                ..Saved::default()
            };
            config = config.of_new_session();
        } else {
            state.session.clone_from(known);
        }
        state.dir.clone_from(&spawning.dir);
        (state.opened, state.refused, state.stream.running) = (false, false, false);
        let tools = chat.tools().await;
        let harness = attnx.def.id().clone();
        let applied = Applied {
            agent: spawning.agent,
            harness,
            tools_hash: spawning.desired.tools_hash.clone(),
            desired_gen: spawning.desired_gen,
            instructed: true,
            instructions_in_session: true,
            ..Applied::default()
        };
        let (setup, applied) = self
            .setup(
                &spawning.desired,
                &tools,
                &state.session,
                &spawning.dir,
                applied,
            )
            .await?;
        let keys = attnx.keys(ctx, &applied.model).await?;
        (state.keys, state.release) = (keys.of, attnx.program.kept().await);
        let (argv, env) = match spawning.in_server {
            true => Default::default(),
            false => {
                let env = self.env(keys.env, tools).await?;
                (self.own_process(&state.session).await?, env)
            }
        };
        self.main.sync(&state.session, head.position).await?;
        state.stream.stopping |= self.main.turn.stopped;
        config.stream.stop_on_open |= state.stream.given_up;
        let goes_back = head.open_from.is_some() && !is_lost;
        let open = Command::Open {
            protocol: PROTOCOL_VERSION,
            conversation: config.stream.conversation,
            after: config.stream.after,
            fork: goes_back,
            setup,
        };
        let mut out = vec![open.encode()];
        if !(goes_back || config.stream.conversation > FIRST_CONVERSATION) {
            out.extend(self.main.sent_again(&state.stream, &config.stream).await?);
        }
        Ok(Spawn {
            argv,
            env,
            dir: spawning.dir,
            out,
            state: Some(state.encode()?),
            applied: Some(applied),
            lost_session,
        })
    }

    /// The command of an attnx that has the session in a file of the chat's own.
    async fn own_process(&self, session: &str) -> Result<Vec<String>, Error> {
        let executable = self.attnx.executable().await?;
        let folder = self.main.chat.folder();
        let database = filepath::join(&[&folder, &format!("{session}.db")]);
        files::run(move |fs| filepath::mkdir_all(fs, &folder, 0o700)).await?;
        let args = ["serve", "--stdio", "--session", &database];
        Ok([vec![executable], args.map(String::from).into()].concat())
    }

    async fn env(&self, mut own: Vec<String>, tools: Tools) -> Result<Vec<String>, Error> {
        let servers = mcp_servers(tools, false);
        if !servers.is_empty() {
            own.push(format!("{MCP_SERVERS_ENV}={}", golang::json(&servers)?));
        }
        let host = &self.attnx.host;
        let environment = self.attnx.environment()?;
        own.extend(environment.into_iter().filter(|set| set.contains('=')));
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
        session: &str,
        dir: &str,
        applied: Applied,
    ) -> Result<(Setup, Applied), Error> {
        let def = &self.attnx.def;
        let sessions = self.attnx.host.sessions();
        let has_attn = tools.attn.is_some();
        let (text, version) = sessions
            .instructions(self.main.chat.id(), has_attn, &tools.launch_map)
            .await;
        let mode = def.permission_mode(desired.permission_mode.as_str());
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
        let extra_tools = match is_in_server(session) && has_attn {
            true => {
                let named = self.main.chat.bot_tools().await.into_iter();
                named
                    .map(|tool| [def.approved_prefix, tool].concat())
                    .collect()
            }
            false => Vec::new(),
        };
        let mut setup = Setup {
            cwd: dir.into(),
            instructions: text,
            free_tools,
            extra_tools,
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
