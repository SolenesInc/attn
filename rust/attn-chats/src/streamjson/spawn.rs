use std::collections::BTreeMap;
use std::sync::Arc;

use attn_adapters::chatdef::Definition;
use attn_adapters::claude::identity;
use attn_claude_sdk::claudesdk::{
    Beginning, CanUseTool, McpServerConfig, Options, Raw, Record, SYSTEM_PROMPT_PRESET,
    SystemPrompt, prepare_startup, to_raw,
};
use attn_foundation::launchenv::{self, Agent};
use attn_harness::Error;
use attn_harness::chatlog::{Applied, Desired, Head};
use attn_harness::harness::{AGENT_CREDENTIAL_ENV, Kind, chat_anchor};
use attn_rt::{files, random};
use attn_transcript::hooks::{self, Hooks};
use serde::Serialize;

use super::effects::begin;
use super::mapper::Mapper;
use super::state::{Model, Saved};
use crate::chat::{McpServer, Reach, Spawn, Spawning, Tools};

const SYSTEM_PROMPT: &str = "claude_code";
const CHAT_TITLE: &str = "attn chat";
const DISALLOWED_TOOLS: [&str; 1] = ["AskUserQuestion"];
/// What the SDK adds to an environment that its caller did not give.
const INHERITED_ENV_SDK_ADDS: &str = "NoDefaultCurrentDirectoryInExePath=1";

/// Claude Code otherwise keeps notes for itself that the user never sees.
const NO_NOTES_OF_ITS_OWN: &str = "CLAUDE_CODE_DISABLE_AUTO_MEMORY=1";

/// What the program is started with, and what the chat then knows of it.
struct Prepared {
    options: Options,
    runs: Model,
    instructions_version: i64,
}

impl Mapper {
    pub(super) async fn start(&mut self, spawning: Spawning) -> Result<Spawn, Error> {
        let head = self.chat.log().head().await?;
        let prepared = self.options(&spawning, &head).await?;
        let agent_mode = prepared.options.permission_mode.clone();
        let launch = prepare_startup(prepared.options, &[]).await?;
        let beginning = Beginning {
            at: self.now(),
            seed: seed(),
            startup: true,
            ..Beginning::default()
        };
        let (core, out) = begin(&launch, beginning);
        let runs = prepared.runs;
        let harness = self.chat.harness().id().clone();
        let permission_mode = if head.applied.harness.is_empty() || head.applied.harness == harness
        {
            head.applied.permission_mode.clone()
        } else {
            String::new()
        };
        let applied = Applied {
            agent: spawning.agent,
            harness,
            model: runs.id.clone(),
            effort: runs.effort.clone(),
            instructions_version: prepared.instructions_version,
            instructed: true,
            instructions_in_session: true,
            tools_hash: spawning.desired.tools_hash,
            desired_gen: spawning.desired_gen,
            agent_mode: agent_mode.unwrap_or_default(),
            permission_mode,
            ..Applied::default()
        };
        let state = Saved::new(core, runs).encode()?;
        Ok(Spawn {
            argv: [vec![launch.command], launch.args].concat(),
            env: launch.env,
            dir: launch.dir,
            out,
            state: Some(state),
            applied: Some(applied),
        })
    }

    async fn environment(&self, def: &Definition, tools: &Tools) -> Vec<String> {
        let (chat, host) = (&self.chat, self.chat.host());
        let credential = tools.attn.iter();
        let credential = credential.map(|attn| {
            let value = &attn.credential;
            format!("{AGENT_CREDENTIAL_ENV}={value}")
        });
        let in_attn = Agent {
            name: def.id().clone(),
            caller: chat_anchor(chat.id()).to_string(),
            attn: files::outside(launchenv::active_attn_executable).await,
            own: credential.collect(),
            routing: host.spawn_routing_env(),
        };
        let extra = chat.harness().extra_env(tools.attn.as_ref());
        let env = launchenv::merge_environment(&host.login_env().await, &extra);
        let mut env = identity(&in_attn.env(&env));
        env.push(INHERITED_ENV_SDK_ADDS.into());
        if (host.sessions().launch_info(chat.id(), def.id()).await).attn_remembers {
            env.push(NO_NOTES_OF_ITS_OWN.into());
        }
        env
    }

    async fn options(&self, spawning: &Spawning, head: &Head) -> Result<Prepared, Error> {
        let (chat, host) = (&self.chat, self.chat.host());
        let def = chat.harness().def();
        let executable = host.executable(def.id(), Kind::Chat, &def.executable, "");
        let executable = executable.await?;
        let tools = chat.tools().await;
        let offered = tools.attn.is_some();
        let mut options = Options::default();
        options.path_to_claude_code_executable = Some(executable);
        options.env = Some(self.environment(def, &tools).await);
        options.can_use_tool = Some(chat_answers_every_call());
        options.allow_dangerously_skip_permissions = Some(true);
        options.disallowed_tools = Some(DISALLOWED_TOOLS.map(String::from).into());
        options.include_partial_messages = Some(true);
        options.settings = Some(chat_settings(&tools.launch_map));
        options.cwd = Some(spawning.dir.clone()).filter(|dir| !dir.is_empty());
        let mode = def.permission_mode(&spawning.desired.permission_mode);
        let mode = def.modes.get(mode).copied().unwrap_or_default();
        options.permission_mode = Some(mode.into());
        let sessions = host.sessions();
        let (text, instructions_version) = sessions
            .instructions(chat.id(), offered, &tools.launch_map)
            .await;
        options.system_prompt = Some(SystemPrompt {
            prompt_type: SYSTEM_PROMPT_PRESET.into(),
            preset: SYSTEM_PROMPT.into(),
            append: Some(text).filter(|text| !text.is_empty()),
            snapshot: (instructions_version != 0).then_some(false),
            ..SystemPrompt::default()
        });
        options.allowed_tools = offered.then(|| def.approved_tools());
        let servers = mcp_servers(&tools);
        options.mcp_servers = (!servers.0.is_empty()).then_some(servers);
        let mut runs = Model::default();
        if spawning.desired.harness == *def.id() {
            runs = set_model(&mut options, &spawning.desired);
        }
        match (&head.open_from, &head.agent_session[..]) {
            (Some(from), _) => {
                options.resume = Some(from.session.clone());
                options.fork_session = Some(true);
                options.resume_session_at = Some(from.at.clone());
            }
            (None, "") => options.title = Some(CHAT_TITLE.into()),
            (None, session) => options.resume = Some(session.into()),
        }
        Ok(Prepared {
            options,
            runs,
            instructions_version,
        })
    }
}

fn seed() -> u64 {
    let bytes = random::bytes(8).into_iter();
    bytes.fold(0, |seed, byte| seed << 8 | u64::from(byte))
}

fn chat_settings(launch_map: &str) -> Raw {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Settings {
        idle_compaction: bool,
        #[serde(skip_serializing_if = "Hooks::is_empty")]
        hooks: Hooks,
    }
    to_raw(&Settings {
        idle_compaction: false,
        hooks: hooks::for_subagents(launch_map),
    })
}

fn mcp_servers(tools: &Tools) -> Record<McpServerConfig> {
    #[derive(Serialize)]
    struct Attn<'a> {
        headers: BTreeMap<&'a str, String>,
        #[serde(rename = "type")]
        kind: &'a str,
        url: &'a str,
    }
    let named = |name: &str, json: Raw| {
        let config = McpServerConfig {
            json: Some(json),
            ..McpServerConfig::default()
        };
        (name.to_string(), config)
    };
    let attn = tools.attn.iter().map(|attn| {
        let bearer = format!("Bearer ${{{AGENT_CREDENTIAL_ENV}}}");
        let server = Attn {
            headers: BTreeMap::from([("Authorization", bearer)]),
            kind: "http",
            url: &attn.url,
        };
        named(&attn.name, to_raw(&server))
    });
    let plugins = tools.plugins.iter();
    let plugins = plugins.map(|server| named(&server.name, plugin_server(server)));
    Record(attn.chain(plugins).collect())
}

fn plugin_server(server: &McpServer) -> Raw {
    #[derive(Serialize)]
    #[serde(tag = "type", rename_all = "lowercase")]
    enum Plugin<'a> {
        Http {
            url: &'a str,
            #[serde(skip_serializing_if = "BTreeMap::is_empty")]
            headers: &'a BTreeMap<String, String>,
        },
        Stdio {
            command: &'a str,
            #[serde(skip_serializing_if = "<[String]>::is_empty")]
            args: &'a [String],
            #[serde(skip_serializing_if = "BTreeMap::is_empty")]
            env: &'a BTreeMap<String, String>,
        },
    }
    to_raw(&match &server.reach {
        Reach::Url { url, headers, .. } => Plugin::Http { url, headers },
        Reach::Command {
            command, args, env, ..
        } => Plugin::Stdio { command, args, env },
    })
}

fn set_model(options: &mut Options, desired: &Desired) -> Model {
    let set = |text: &str| Some(text.to_string()).filter(|text| !text.is_empty());
    options.model = set(desired.model.id());
    options.effort = set(&desired.effort);
    Model {
        id: desired.model.id().into(),
        effort: desired.effort.clone(),
    }
}

/// Tells the SDK that its caller answers can_use_tool. The mapper answers it, so nothing calls this.
fn chat_answers_every_call() -> CanUseTool {
    Arc::new(|_, _, _, _| {
        Box::pin(async { Err("a chat answers can_use_tool in its mapper".into()) })
    })
}
