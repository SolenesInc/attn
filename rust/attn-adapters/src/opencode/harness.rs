use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use attn_foundation::setting;
use attn_harness::Error;
use attn_harness::harness::{
    Adapter, AdapterFacts, AssistantWindow, Availability, CallerEnv, CallerResolver, Command,
    Conversation, ConversationRef, ConversationStore, Ending, Executable, Health, Host, Kind,
    LaunchConversation, LaunchRequest, Lifetime, Models, OneShot, Options,
    PLUGIN_CONFIG_CHANGED_KEY, Planned, RecoverPoint, Released, SessionFacts, TerminalEvent,
    TerminalID, TerminalView, TranscriptUnavailable, direct_command,
};
use attn_protocol::{HarnessModel, TranscriptActivityResult};
use attn_rt::golang::{filepath, quote};
use attn_rt::{CancelCtx, pausepoint};
use attn_transcript::transcript::{EventPage, PageOptions};
use futures_util::future::BoxFuture;
use parking_lot::Mutex;
use sha2::{Digest, Sha256};

use super::api::{CreateSession, Endpoint, Location, Message, ModelRef};
use super::caller::{CONVERSATION_ENV, PROFILE_ENV, tool_subject};
use super::conversation::PendingCompaction;
use super::server::{CALL_LIMIT, Held, ProfileServer, START_LIMIT, ServerState};
use super::view::{LINK_KIND, OpenView};
use super::{Known, doing, is};
use crate::server::{
    self, After, Config, Server, ServerProcesses, Spec, Supervisor, Swapped, idle_soon,
    release_if_idle,
};

pub(super) const ID: &str = "opencode";
/// The server that no profile uses, for models and calls of the machine.
pub(super) const MACHINE_SCOPE: &str = "\0machine";
pub const EXECUTABLE_ENV: &str = "ATTN_OPENCODE_EXECUTABLE";
const VIEW_ENV: &str = "ATTN_OPENCODE_VIEW";
const LAUNCH_ENV: &str = "ATTN_OPENCODE_LAUNCH";
pub const SERVER_TERMINAL_PREFIX: &str = "opencode-server-";
const OWNER: &str = "opencode-server";
const SERVER_ASKING: &str = "opencode-server-asking";
const SERVER_IDLE: &str = "opencode-server-idle";

pub fn server_terminal(profile: &str) -> TerminalID {
    server::terminal_id(SERVER_TERMINAL_PREFIX, profile)
}

pub fn facts() -> AdapterFacts {
    AdapterFacts {
        options: Options {
            resume: true,
            yolo: true,
            auto_approve_unreviewed: true,
            initial_prompt: true,
            launch_instructions: true,
            model_pin: true,
            effort_pin: true,
            model_efforts: true,
            ..Options::default()
        },
        executable: executable(),
        model_discovery: true,
        server_terminal: Some(Arc::new(server_terminal)),
        caller: CallerEnv {
            scope: PROFILE_ENV.into(),
            conversation: CONVERSATION_ENV.into(),
        },
        ..AdapterFacts::default()
    }
}

fn executable() -> Executable {
    Executable {
        default: "opencode".into(),
        env: EXECUTABLE_ENV.into(),
        own: String::new(),
    }
}

pub(super) struct Runtime {
    pub host: Arc<dyn Host>,
    pub sup: Supervisor<ServerState>,
    /// Held while a view opens or closes, with its file, its record and its socket.
    pub view_changes: tokio::sync::Mutex<()>,
    pub views: Mutex<BTreeMap<TerminalID, OpenView>>,
    /// By conversation.
    pub compacts: Mutex<BTreeMap<String, PendingCompaction>>,
}

/// OpenCode in a terminal, with its conversations in a server of the profile.
#[derive(Clone)]
pub(super) struct OpenCode(pub Arc<Runtime>);

pub fn new(host: &dyn Fn(&str) -> Arc<dyn Host>) -> Arc<dyn Adapter> {
    Arc::new(OpenCode::new(host(OWNER)))
}

pub(super) fn profile_label(profile: &str) -> &str {
    match profile {
        MACHINE_SCOPE => "machine",
        profile => profile,
    }
}

impl Server for Runtime {
    type State = ServerState;
    type Prepared = ();

    fn supervisor(&self) -> &Supervisor<ServerState> {
        &self.sup
    }

    fn state(&self, _profile: &str, _terminal: &str) -> ServerState {
        ServerState::default()
    }

    async fn desired(&self, profile: &str) -> Option<Spec> {
        self.desired_spec(profile).await
    }

    async fn is_quiet(&self, server: &ProfileServer) -> bool {
        !self.has_session(&server.profile).await
    }

    async fn is_needed(&self, server: &ProfileServer) -> bool {
        self.has_session(&server.profile).await
    }

    async fn prepare_swap(
        self: &Arc<Self>,
        _server: &ProfileServer,
        _desired: &Spec,
        _now: bool,
    ) -> Result<(), Error> {
        Ok(())
    }

    async fn swap(
        self: &Arc<Self>,
        server: &ProfileServer,
        desired: &Spec,
        _now: bool,
        (): (),
    ) -> Swapped {
        Swapped {
            after: None,
            refused: self.swap_drifted(server, desired).await.err(),
        }
    }

    async fn stop_idle(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        server: &ProfileServer,
    ) -> Result<(), Error> {
        self.stop_idle_server(ctx, server).await
    }

    async fn on_exit(self: &Arc<Self>, _ctx: &CancelCtx, server: &ProfileServer) -> Option<After> {
        self.server_exited(server).await
    }
}

pub(super) fn pinned_model(model: &str, effort: &str) -> Result<Option<ModelRef>, Error> {
    if model.is_empty() {
        return match effort {
            "" => Ok(None),
            _ => Err("OpenCode takes an effort only with a model".into()),
        };
    }
    match model.split_once('/') {
        Some((provider, id)) if !provider.is_empty() && !id.is_empty() => Ok(Some(ModelRef {
            provider: provider.into(),
            id: id.into(),
            variant: effort.into(),
        })),
        _ => Err(format!("OpenCode model {} names no provider; pick one from the model list, such as provider/model", quote(model)).into()),
    }
}

/// The first bytes of a text's SHA-256, in hexadecimal.
pub(super) fn digest(text: &str, bytes: usize) -> String {
    let sum = Sha256::digest(text.as_bytes());
    sum[..bytes].iter().map(|b| format!("{b:02x}")).collect()
}

pub(super) fn root_id(session: &str) -> String {
    format!("ses_attn{}", digest(session, 11))
}

fn message_of(conversation: &str, kind: char) -> String {
    let conversation = conversation.strip_prefix("ses_").unwrap_or(conversation);
    format!("msg_{conversation}{kind}")
}

pub(super) fn instructions_id(conversation: &str) -> String {
    message_of(conversation, 'i')
}

pub(super) async fn list_models(ctx: &CancelCtx, at: &Endpoint) -> Result<Models, Error> {
    let listed = at.models(ctx).await?;
    let models = listed.into_iter().map(|listed| {
        let effort_levels: Vec<String> = listed.variants.into_iter().map(|v| v.id).collect();
        let effort_support = match effort_levels.is_empty() {
            true => attn_protocol::ModelCapabilitySupport::Unsupported,
            false => attn_protocol::ModelCapabilitySupport::Supported,
        };
        HarnessModel {
            harness: ID.into(),
            id: format!("{}/{}", listed.provider, listed.id),
            name: listed.name,
            provider: listed.provider,
            tier_name: Some(listed.id),
            effort_levels,
            effort_support,
            access: attn_protocol::ModelCapabilitySupport::Unknown,
            ..HarnessModel::default()
        }
    });
    Ok(Models {
        list: models.collect(),
        detail: "Models this profile's OpenCode server offers. Listing a model does not confirm account access.".into(),
    })
}

impl Runtime {
    pub fn logf(&self, line: &str) {
        self.host.logf(&format!("opencode: {line}"));
    }

    pub async fn enabled(&self) -> bool {
        let stored = self.host.setting(&setting::OPEN_CODE_TERMINAL_ENABLED);
        setting::parse_bool(&stored.await)
    }

    pub async fn binary(&self, configured: &str) -> Result<String, Error> {
        let configured = match configured {
            "" => {
                let named = setting::TERMINAL_EXECUTABLE.named(ID);
                self.host.setting(&named).await.trim().to_string()
            }
            configured => configured.into(),
        };
        let host = &self.host;
        host.executable(ID, Kind::Terminal, &executable(), &configured)
            .await
    }

    /// The conversation of the launch, made in the server when the launch names none.
    async fn launched_conversation(
        &self,
        ctx: &CancelCtx,
        at: &Endpoint,
        mut req: LaunchRequest,
    ) -> Result<String, Error> {
        let (ctx, _limit) = ctx.with_timeout(CALL_LIMIT);
        if !req.conversation.is_empty() {
            return match at.session(&ctx, &req.conversation).await {
                Ok(info) => Ok(info.id),
                Err(err) if is(&err, Known::NotFound) => {
                    Err(missing(&req.conversation, &req.profile))
                }
                Err(err) => Err(err),
            };
        }
        let model = pinned_model(req.options.model.id(), &req.options.effort)?;
        let (id, dir) = (root_id(req.session.as_str()), filepath::clean(&req.dir));
        let asked = CreateSession {
            id: id.clone(),
            location: Location {
                directory: dir.clone(),
            },
            model,
            metadata: BTreeMap::from([("attn", req.session.to_string())]),
            permissions: Vec::new(),
        };
        let created = at.create_session(&ctx, &asked).await;
        let created = created.map_err(doing("create the OpenCode conversation"))?;
        if created.metadata.attn != req.session.as_str() || created.location.directory != dir {
            let refusal = format!("OpenCode conversation {id} already belongs to another launch");
            return Err(refusal.into());
        }
        let served = self.host.server_tools(&tool_subject(&req.profile)).await;
        req.guidance.agent_tools =
            served.is_some() && at.config == server::digest(&self.server_env(&req.profile).await);
        let instructions = req.guidance.instructions();
        if !instructions.is_empty() {
            let message = Message {
                id: instructions_id(&id),
                text: instructions,
                resume: false,
                delivery: "",
            };
            let given = at.synthetic(&ctx, &id, &message).await;
            given.map_err(doing("give the OpenCode conversation attn's instructions"))?;
        }
        if !req.initial_prompt.trim().is_empty() {
            let message = Message {
                id: message_of(&id, 'p'),
                text: req.initial_prompt,
                resume: true,
                delivery: "",
            };
            let sent = at.prompt(&ctx, &id, &message).await;
            sent.map_err(doing("send the initial prompt"))?;
        }
        Ok(id)
    }

    async fn dropped(self: &Arc<Self>, terminal: &str) {
        if let Some(profile) = self.close_view(terminal).await {
            idle_soon(self, &profile);
        }
    }

    pub async fn profile_of(&self, conversation: &ConversationRef) -> String {
        if !conversation.profile.is_empty() {
            return conversation.profile.clone();
        }
        let session = self
            .host
            .sessions()
            .get(conversation.session.as_str())
            .await;
        session.map_or(String::new(), |session| session.profile_id.into_inner())
    }
}

/// The conversation is not in the server.
#[derive(Debug)]
struct Missing {
    conversation: String,
    profile: String,
}

impl std::fmt::Display for Missing {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            to,
            "OpenCode conversation {} is not in profile {}'s OpenCode server",
            self.conversation,
            profile_label(&self.profile)
        )
    }
}

impl std::error::Error for Missing {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&Known::NotFound)
    }
}

fn missing(conversation: &str, profile: &str) -> Error {
    let (conversation, profile) = (conversation.into(), profile.into());
    Missing {
        conversation,
        profile,
    }
    .into()
}

struct Recovering<'a> {
    r: &'a Arc<Runtime>,
    ctx: &'a CancelCtx,
}

impl ServerProcesses for Recovering<'_> {
    fn terminal(&self, profile: &str) -> TerminalID {
        server_terminal(profile)
    }

    async fn launched(&self, session: &str) -> bool {
        self.r.launched(session).await
    }

    async fn reconnect(&self, ctx: &CancelCtx, profile: &str) -> Result<(), Error> {
        let (ctx, _limit) = ctx.with_timeout(CALL_LIMIT);
        if !self.r.serves(profile).await {
            let terminals = self.r.host.terminals();
            return terminals
                .remove(&ctx, server_terminal(profile).as_str())
                .await;
        }
        self.r.ensure(&ctx, profile, "", "").await?;
        Ok(())
    }

    async fn missing(&self, profile: &str) {
        self.r.server_missing(self.ctx, profile).await;
    }
}

impl OpenCode {
    pub fn new(host: Arc<dyn Host>) -> OpenCode {
        let sup = Supervisor::new(Config {
            name: "opencode",
            terminal_prefix: SERVER_TERMINAL_PREFIX,
            host: host.clone(),
            stop_grace: CALL_LIMIT,
            start_timeout: START_LIMIT,
            start_cooldown: std::time::Duration::ZERO,
            idle_pause_point: Some(SERVER_IDLE),
            exit_pause_point: None,
        });
        OpenCode(Arc::new(Runtime {
            host,
            sup,
            view_changes: tokio::sync::Mutex::default(),
            views: Mutex::default(),
            compacts: Mutex::default(),
        }))
    }

    async fn list_models(
        &self,
        ctx: &CancelCtx,
        profile: &str,
        refresh: bool,
    ) -> Result<Models, Error> {
        if refresh {
            self.0.reload_models(ctx, profile).await?;
        }
        let profile = match profile {
            "" => MACHINE_SCOPE,
            profile => profile,
        };
        let Held { at, lease } = self.0.ensure_held(ctx, profile).await?;
        self.0.warm(ctx, &self.0.server(profile), &at).await;
        let listed = list_models(ctx, &at).await;
        drop(lease);
        listed
    }

    async fn launch_view(&self, ctx: &CancelCtx, req: LaunchRequest) -> Result<Command, Error> {
        let r = &self.0;
        let req = req.normalize(&facts());
        if req.conversation.is_empty() && !r.enabled().await {
            return Err(Known::Off.into());
        }
        let resumed = ConversationRef {
            harness: ID.into(),
            session: req.session.clone(),
            profile: req.profile.clone(),
            id: req.conversation.clone(),
            ..ConversationRef::default()
        };
        self.admitted(&resumed).await?;
        let (profile, terminal) = (req.profile.clone(), req.terminal.clone());
        let at = r
            .ensure(ctx, &profile, &req.executable, req.session.as_str())
            .await?;
        r.write_observer().await?;
        let conversation = r.launched_conversation(ctx, &at, req).await?;
        let launch = r.new_launch(terminal.as_str()).await?;
        let socket = r
            .open_view(terminal.as_str(), &profile, &conversation, &launch)
            .await?;
        let argv = [&at.binary, "--server", &at.url, "--session", &conversation];
        let mut env = r.view_dirs(&profile).await;
        env.push(format!("OPENCODE_SERVER_PASSWORD={}", at.password));
        env.push(format!("{VIEW_ENV}={socket}"));
        env.push(format!("{LAUNCH_ENV}={launch}"));
        let command = direct_command(EXECUTABLE_ENV, &at.binary, &argv.map(String::from), &env);
        Ok(Command {
            executable: at.binary,
            ..command
        })
    }

    async fn admitted(&self, conversation: &ConversationRef) -> Result<(), Error> {
        if conversation.id.is_empty() {
            return Ok(());
        }
        let sessions = self.0.host.sessions();
        for session in sessions.list().await {
            if session.profile_id.as_str() != conversation.profile
                && session.agent == ID
                && sessions.conversation(session.id.as_str()).await == conversation.id
            {
                let id = &conversation.id;
                let refusal = format!("OpenCode conversation {id} belongs to another profile");
                return Err(refusal.into());
            }
        }
        Ok(())
    }

    /// Whether the server that runs has the conversation. One that does not run is not started for it.
    async fn lookup(&self, ctx: &CancelCtx, conversation: &ConversationRef) -> Result<(), Error> {
        let id = &conversation.id;
        if id.is_empty() {
            return Err(missing(id, &conversation.profile));
        }
        let profile = self.0.profile_of(conversation).await;
        if profile.is_empty() {
            return Err(Known::NoProfile.into());
        }
        let Some(Held { at, lease }) = self.0.held_if_running(ctx, &profile).await else {
            return Ok(());
        };
        let found = {
            let (ctx, _limit) = ctx.with_timeout(CALL_LIMIT);
            pausepoint::at(SERVER_ASKING).await;
            at.session(&ctx, id).await
        };
        drop(lease);
        match found {
            Ok(_) => Ok(()),
            Err(err) if is(&err, Known::NotFound) => Err(missing(id, &profile)),
            Err(err) => Err(err),
        }
    }

    async fn recover_views(&self, ctx: &CancelCtx) {
        let r = &self.0;
        let reopen = |view: TerminalView| async move {
            let sessions = r.host.sessions();
            let conversation = match sessions.showing(view.terminal.as_str()) {
                Some(session) => sessions.conversation(session.as_str()).await,
                None => String::new(),
            };
            let launch = r.saved_launch(view.terminal.as_str()).await;
            r.open_view(
                view.terminal.as_str(),
                &view.profile,
                &conversation,
                &launch,
            )
            .await?;
            Ok(())
        };
        server::recover_views(ctx, &*r.host, "opencode", LINK_KIND, reopen).await;
        r.relaunch_orphans(ctx).await;
        for profile in r.sup.profiles() {
            idle_soon(r, &profile);
        }
    }
}

impl Adapter for OpenCode {
    fn facts(&self) -> AdapterFacts {
        facts()
    }

    fn health<'a>(&'a self, _ctx: &'a CancelCtx) -> BoxFuture<'a, Health> {
        Box::pin(async {
            let enabled = self.0.enabled().await;
            let host = &self.0.host;
            host.executable_health(ID, Kind::Terminal, &executable(), enabled)
                .await
        })
    }

    fn models<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        profile: &'a str,
        refresh: bool,
    ) -> BoxFuture<'a, Result<Models, Error>> {
        Box::pin(self.list_models(ctx, profile, refresh))
    }

    fn plan(&self, req: &LaunchRequest) -> Result<Planned, Error> {
        let conversation = match &req.conversation[..] {
            "" => root_id(req.session.as_str()),
            named => named.into(),
        };
        Ok(Planned {
            lifetime: Lifetime::InServer,
            conversation: LaunchConversation::is(conversation),
        })
    }

    fn launch<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        req: LaunchRequest,
    ) -> BoxFuture<'a, Result<Command, Error>> {
        Box::pin(self.launch_view(ctx, req))
    }

    fn conversation(&self, session: &SessionFacts) -> Box<dyn Conversation> {
        super::conversation::of(&self.0, session)
    }

    fn end<'a>(&'a self, _ctx: &'a CancelCtx, ending: Ending) -> BoxFuture<'a, ()> {
        Box::pin(async move { idle_soon(&self.0, &ending.profile) })
    }

    fn terminal<'a>(&'a self, terminal: &'a str, event: TerminalEvent) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            match event {
                TerminalEvent::Exited(exited) if self.0.sup.runs_terminal(terminal) => {
                    server::terminal_exited(&self.0, terminal, exited).await;
                }
                TerminalEvent::Exited(_) | TerminalEvent::Dropped => {
                    self.0.dropped(terminal).await;
                }
                _ => {}
            }
        })
    }

    fn start<'a>(&'a self, _ctx: &'a CancelCtx) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async { Ok(()) })
    }

    fn recover<'a>(&'a self, ctx: &'a CancelCtx, point: RecoverPoint) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            match point {
                RecoverPoint::Processes => {
                    let servers = Recovering { r: &self.0, ctx };
                    server::recover_processes(ctx, &*self.0.host, "opencode", &servers).await;
                }
                RecoverPoint::Views => self.recover_views(ctx).await,
                RecoverPoint::Monitors => {}
            }
        })
    }

    fn setting_changed<'a>(&'a self, key: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if key == setting::TERMINAL_EXECUTABLE.named(ID).key
                || key == setting::OPEN_CODE_TERMINAL_ENABLED.key
                || key == PLUGIN_CONFIG_CHANGED_KEY
            {
                server::reconcile_all_when_quiet(&self.0).await;
            }
        })
    }

    fn released<'a>(&'a self, profile: &'a str, _: Released) -> BoxFuture<'a, ()> {
        Box::pin(release_if_idle(&self.0, profile))
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {
            for open in self.0.views.lock().values() {
                open.view.closed.cancel();
            }
        })
    }

    fn conversations(&self) -> Arc<dyn ConversationStore> {
        Arc::new(self.clone())
    }

    fn caller_resolver(&self) -> Option<&dyn CallerResolver> {
        Some(self)
    }

    fn one_shot(&self) -> Option<Arc<dyn OneShot>> {
        Some(Arc::new(self.clone()))
    }
}

impl ConversationStore for OpenCode {
    fn check<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        refs: &'a [ConversationRef],
    ) -> BoxFuture<'a, HashMap<ConversationRef, Availability>> {
        Box::pin(async move {
            let mut answers = HashMap::with_capacity(refs.len());
            for conversation in refs {
                let answer = match self.lookup(ctx, conversation).await {
                    Ok(()) => Availability {
                        resumable: true,
                        ..Availability::default()
                    },
                    Err(err) => Availability {
                        reason: err.to_string(),
                        check_failed: !is(&err, Known::NotFound),
                        gone: is(&err, Known::NotFound),
                        ..Availability::default()
                    },
                };
                answers.insert(conversation.clone(), answer);
            }
            answers
        })
    }

    fn prepare<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        conversation: &'a ConversationRef,
    ) -> BoxFuture<'a, Result<bool, Error>> {
        Box::pin(async move {
            if conversation.id.is_empty() {
                return Ok(false);
            }
            self.lookup(ctx, conversation).await?;
            Ok(true)
        })
    }

    fn admit<'a>(&'a self, conversation: &'a ConversationRef) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(self.admitted(conversation))
    }

    fn page<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        conversation: &'a ConversationRef,
        options: PageOptions<'a>,
    ) -> BoxFuture<'a, Result<EventPage, Error>> {
        Box::pin(self.read_page(ctx, conversation, options))
    }

    fn last_reply<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        conversation: &'a ConversationRef,
        max: usize,
    ) -> BoxFuture<'a, Result<String, Error>> {
        Box::pin(self.read_last_reply(ctx, conversation, max))
    }

    fn window<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        conversation: &'a ConversationRef,
    ) -> BoxFuture<'a, (AssistantWindow, bool)> {
        Box::pin(async move {
            match self.read_window(ctx, conversation).await {
                Ok(window) => (window, true),
                Err(_) => (AssistantWindow::default(), false),
            }
        })
    }

    fn activity<'a>(
        &'a self,
        _ctx: &'a CancelCtx,
        _conversation: &'a ConversationRef,
        _kind: &'a str,
        _cursor: &'a str,
    ) -> BoxFuture<'a, Result<TranscriptActivityResult, Error>> {
        Box::pin(async { Err(TranscriptUnavailable.into()) })
    }

    fn version<'a>(&'a self, _conversation: &'a ConversationRef) -> BoxFuture<'a, String> {
        Box::pin(async { String::new() })
    }

    fn locate<'a>(&'a self, _conversation: &'a ConversationRef) -> BoxFuture<'a, String> {
        Box::pin(async { String::new() })
    }

    fn id_from_path(&self, _path: &str) -> String {
        String::new()
    }
}
