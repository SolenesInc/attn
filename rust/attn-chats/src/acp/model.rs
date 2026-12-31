use std::collections::BTreeMap;
use std::fmt::Display;
use std::io;
use std::process::Stdio;
use std::time::Duration;

use attn_adapters::chatdef::{Definition, EffortSource};
use attn_foundation::launchenv::Agent;
use attn_harness::harness::Models;
use attn_harness::{Error, Scratch, chatlog};
use attn_machine::supervise::START_DEADLINE;
use attn_network::acp::{
    self, AUTH_AUTHENTICATED, AUTH_TERMINAL, AUTH_UNAUTHENTICATED, AuthCapabilities, AuthMethod,
    AuthStatusUpdate, CATEGORY_MODEL, CATEGORY_THOUGHT_LEVEL, CODE_AUTH_REQUIRED, ConfigOption,
    InitializeResult, METHOD_AUTH_STATUS_UPDATE, METHOD_INITIALIZE, METHOD_SESSION_NEW,
    METHOD_SET_CONFIG_OPTION, Message, NewSessionParams, NewSessionResult, NoResult,
    SetConfigOptionParams, SetConfigOptionResult,
};
use attn_protocol::HarnessModel;
use attn_rt::golang::text::os_error;
use attn_rt::{CancelCtx, gojson, process};
use serde::Serialize;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, ChildStdout};

use super::Harness;
use super::accounts::optional;
use super::compaction::{client_capabilities, initialize};
use super::install::Agents;
use crate::chat::doing;

/// What an agent offers to choose, as it said last.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Config(pub(super) Vec<ConfigOption>);

impl Config {
    pub(super) fn of(raw: &str) -> Config {
        Config(gojson::read(raw.as_bytes()).unwrap_or_default())
    }

    pub(super) fn option(&self, category: &str) -> Option<&ConfigOption> {
        self.0.iter().find(|option| option.category == category)
    }

    pub(super) fn current(&self, category: &str) -> String {
        let option = self.option(category);
        let value = option.and_then(|option| option.current_value.read().ok());
        value.unwrap_or_default()
    }

    /// The values that the agent offers in the category. None when it has no such option.
    pub(super) fn values(&self, category: &str) -> Option<Vec<String>> {
        let options = self.option(category)?.options.iter();
        Some(options.map(|offered| offered.value.clone()).collect())
    }

    pub(super) fn offers(&self, category: &str, value: &str) -> bool {
        let option = self.option(category);
        option.is_some_and(|option| option.options.iter().any(|offered| offered.value == value))
    }

    fn levels(&self) -> Vec<String> {
        self.values(CATEGORY_THOUGHT_LEVEL).unwrap_or_default()
    }

    pub(super) fn model(&self, harness: &str) -> chatlog::Model {
        chatlog::Model {
            harness: harness.into(),
            id: self.current(CATEGORY_MODEL),
            effort: self.current(CATEGORY_THOUGHT_LEVEL),
        }
    }
}

/// What an agent says of itself before any chat runs it.
#[derive(Clone, Debug, Default)]
pub(super) struct Probed {
    pub(super) version: String,
    pub(super) logins: Vec<AuthMethod>,
    pub(super) sign_in: SignIn,
    /// None when the agent opened no session.
    config: Option<Config>,
    /// The efforts of each model that the agent told them of.
    efforts: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum SignIn {
    #[default]
    Unknown,
    In {
        account: String,
    },
    Out,
}

/// Ends a probe whose agent never answers, or never says who is signed in. Receipt (2026-12-20): opencode v2.4.5 on a
/// fresh config folder answered 0.86 to 1.11 s after starting, three probes one after another.
const PROBE_TRIPWIRE: Duration = Duration::from_secs(30);
const PROBE_TIMER: &str = "acp-probe";
const PROBE_DIR: &str = "attn-acp-probe-";
/// Go's limit for a line of the agent.
const MAX_LINE: usize = 16 << 20;
const UNEXPECTED_EOF: &str = "unexpected EOF";

impl Harness {
    pub(super) async fn offered_models(&self, ctx: &CancelCtx) -> Result<Models, Error> {
        let name = &self.chats.def().harness.display_name;
        let asked = match self.probe(ctx).await {
            Ok(said) if said.sign_in == SignIn::Out && said.config.is_none() => {
                Err("it asks you to sign in first".into())
            }
            asked => asked,
        };
        let said = asked.map_err(|err| doing(format!("ask {name} for its models"), err))?;
        Ok(Models {
            list: catalog(self.chats.def(), &said),
            detail: format!("Models {name} offers a new chat."),
        })
    }

    /// Starts the agent for one session, and asks what it is and offers.
    pub(super) async fn probe(&self, ctx: &CancelCtx) -> Result<Probed, Error> {
        let executable = self.agents().executable().await?;
        let dir = Scratch::dir(PROBE_DIR).await?;
        let probed = self.probe_in(ctx, &executable, dir.path()).await;
        dir.remove().await;
        probed
    }

    async fn probe_in(
        &self,
        ctx: &CancelCtx,
        executable: &str,
        dir: &str,
    ) -> Result<Probed, Error> {
        let source = self.chats.def().efforts;
        let probe = |agent| probe_session(agent, dir, source);
        let agents = self.agents();
        agents
            .run_for(ctx, executable, dir, PROBE_TRIPWIRE, probe)
            .await
    }
}

impl Agents<'_> {
    /// Runs the agent in no chat, only for what `ask` asks of it.
    pub(super) async fn run_for<T, F>(
        &self,
        ctx: &CancelCtx,
        executable: &str,
        dir: &str,
        tripwire: Duration,
        ask: impl FnOnce(Asking) -> F + Send,
    ) -> Result<T, Error>
    where
        F: Future<Output = Result<T, Error>> + Send,
    {
        let env = self.env(executable, Agent::default(), None).await;
        let unstarted =
            |why: &(dyn Display + Sync)| Error::from(format!("start {executable}: {why}"));
        if let Some(ended) = ctx.err() {
            return Err(doing(format!("start {executable}"), ended));
        }
        let def = self.chats.def();
        let mut command = process::command(executable);
        command
            .args(&def.args)
            .current_dir(dir)
            .env_clear()
            .envs(env.iter().filter_map(|entry| entry.split_once('=')))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let mut child = process::spawn(START_DEADLINE, command)
            .await
            .map_err(|err| {
                let why = os_error(&err);
                unstarted(&format!("fork/exec {executable}: {why}"))
            })?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(unstarted(&"the program started without its pipes"));
        };
        let clock = self.chats.host().clock();
        let mut tripwire = clock.new_timer(PROBE_TIMER, tripwire);
        let agent = Asking {
            calls: stdin,
            lines: BufReader::new(stdout),
            asked: 0,
            sign_in: SignIn::Unknown,
        };
        let answered = tokio::select! {
            biased;
            ended = ctx.done() => Err(ended.into()),
            answered = ask(agent) => answered,
            _ = tripwire.fired() => Err(UNEXPECTED_EOF.into()),
        };
        tripwire.stop();
        let _ = child.start_kill();
        let _ = child.wait().await;
        answered
    }
}

/// An agent that runs for attn's own calls, and what it said without being asked.
pub(super) struct Asking {
    calls: ChildStdin,
    lines: BufReader<ChildStdout>,
    asked: i64,
    sign_in: SignIn,
}

impl Asking {
    pub(super) async fn call(
        &mut self,
        method: &str,
        params: &(impl Serialize + Sync),
    ) -> Result<Message, Error> {
        self.asked += 1;
        let id = self.asked;
        let line = acp::request(id, method, params)? + "\n";
        let sent = async {
            self.calls.write_all(line.as_bytes()).await?;
            self.calls.flush().await
        };
        let sent = sent.await;
        sent.map_err(|err| format!("write |1: {}", os_error(&err)))?;
        while let Some(line) = self.line().await? {
            let Ok(message) = Message::parse(&line) else {
                continue;
            };
            if message.is_notification() && message.method == METHOD_AUTH_STATUS_UPDATE {
                self.sign_in = sign_in_of(&message);
            }
            let answers = message.id.as_ref().and_then(acp::Id::as_number);
            if message.is_response() && answers == Some(id) {
                return Ok(message);
            }
        }
        Err(UNEXPECTED_EOF.into())
    }

    async fn line(&mut self) -> Result<Option<Vec<u8>>, Error> {
        let mut line = Vec::new();
        let mut within = (&mut self.lines).take(MAX_LINE as u64);
        let read = within.read_until(b'\n', &mut line).await;
        read.map_err(|err: io::Error| format!("read |0: {}", os_error(&err)))?;
        match line.len() {
            0 => Ok(None),
            MAX_LINE if !line.ends_with(b"\n") => Err("bufio.Scanner: token too long".into()),
            _ => Ok(Some(line)),
        }
    }

    /// The efforts of each model, read from the session as it switches from one to the next.
    async fn switched_efforts(
        &mut self,
        session: &str,
        config: &Config,
    ) -> Result<BTreeMap<String, Vec<String>>, Error> {
        let Some(models) = config.option(CATEGORY_MODEL) else {
            return Ok(BTreeMap::new());
        };
        let starting = (config.current(CATEGORY_MODEL), config.levels());
        let mut efforts = BTreeMap::from([starting]);
        for model in &models.options {
            if efforts.contains_key(&model.value) {
                continue;
            }
            let params = SetConfigOptionParams {
                session_id: session.into(),
                config_id: models.id.clone(),
                value: model.value.clone(),
            };
            let answer = self.call(METHOD_SET_CONFIG_OPTION, &params).await?;
            if let Ok(switched) = answer.decode_result::<SetConfigOptionResult>() {
                let levels = Config(switched.config_options).levels();
                efforts.insert(model.value.clone(), levels);
            }
        }
        Ok(efforts)
    }
}

async fn probe_session(
    mut agent: Asking,
    dir: &str,
    source: EffortSource,
) -> Result<Probed, Error> {
    let mut capabilities = client_capabilities();
    capabilities.auth = Some(AuthCapabilities { terminal: true });
    let answer = agent
        .call(METHOD_INITIALIZE, &initialize(capabilities))
        .await?;
    let said: InitializeResult = answer.decode_result()?;
    let logins = said.auth_methods.into_iter();
    let mut probed = Probed {
        version: said.agent_info.unwrap_or_default().version,
        logins: logins
            .filter(|method| method.kind == AUTH_TERMINAL)
            .collect(),
        ..Probed::default()
    };
    let params = NewSessionParams {
        cwd: dir.into(),
        ..NewSessionParams::default()
    };
    let answer = agent.call(METHOD_SESSION_NEW, &params).await?;
    let session: NewSessionResult = match answer.decode_result() {
        Err(NoResult::Refused(refused)) if refused.code == CODE_AUTH_REQUIRED => {
            probed.sign_in = SignIn::Out;
            return Ok(probed);
        }
        session => session?,
    };
    let config = Config(session.config_options);
    probed.efforts = match source {
        EffortSource::BySwitching => agent.switched_efforts(&session.session_id, &config).await?,
        _ => {
            let models = config.values(CATEGORY_MODEL).unwrap_or_default();
            models
                .into_iter()
                .map(|model| (model, Vec::new()))
                .collect()
        }
    };
    probed.config = Some(config).filter(|config| !config.0.is_empty());
    probed.sign_in = agent.sign_in;
    Ok(probed)
}

fn sign_in_of(message: &Message) -> SignIn {
    let update: AuthStatusUpdate = message.params.read().unwrap_or_default();
    match &update.state[..] {
        AUTH_AUTHENTICATED => {
            let active = update.accounts.into_iter().rfind(|account| account.active);
            SignIn::In {
                account: active.unwrap_or_default().label,
            }
        }
        AUTH_UNAUTHENTICATED => SignIn::Out,
        _ => SignIn::Unknown,
    }
}

fn catalog(def: &Definition, said: &Probed) -> Vec<HarnessModel> {
    let nothing = Config::default();
    let offered = said.config.as_ref().unwrap_or(&nothing);
    let Some(models) = offered.option(CATEGORY_MODEL) else {
        return Vec::new();
    };
    let current = offered.current(CATEGORY_MODEL);
    let effort = match def.efforts {
        EffortSource::None => String::new(),
        _ => offered.current(CATEGORY_THOUGHT_LEVEL),
    };
    let listed = models.options.iter().map(|model| {
        let levels = said.efforts.get(&model.value);
        let effort_support = match levels.map(Vec::is_empty) {
            None => attn_protocol::ModelCapabilitySupport::Unknown,
            Some(true) => attn_protocol::ModelCapabilitySupport::Unsupported,
            Some(false) => attn_protocol::ModelCapabilitySupport::Supported,
        };
        let is_current = model.value == current;
        HarnessModel {
            default: is_current.then_some(true),
            harness: def.id().clone(),
            provider: def.provider_id().into(),
            id: model.value.clone(),
            tier_name: Some(model.value.clone()),
            name: model.name.clone(),
            description: model.description.clone(),
            effort_support,
            effort_levels: levels.cloned().unwrap_or_default(),
            default_effort: optional(&effort).filter(|_| is_current),
            access: attn_protocol::ModelCapabilitySupport::Supported,
            one_shot: attn_protocol::ModelCapabilitySupport::Unsupported,
            ..HarnessModel::default()
        }
    });
    listed.collect()
}
