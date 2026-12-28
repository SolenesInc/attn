use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use attn_foundation::command::{self, Caller, SessionInstructionsArgs};
use attn_foundation::launchenv::active_attn_executable;
use attn_foundation::modeltiers::{DEEP, LIGHT, STANDARD};
use attn_foundation::setting::CODEX_TERMINAL_EXECUTABLE;
use attn_harness::harness::{
    Adapter, AdapterFacts, AssistantReply, AssistantWindow, Availability, CallerEnv,
    CallerResolver, Command, Conversation, ConversationRef, ConversationStore, Ending, Executable,
    FolderTrustReader, Harness, Health, Host, Kind, LaunchConversation, LaunchRequest, Lifetime,
    ModelChoice, Models, OneShot, OneShotFailure, OneShotRequest, OneShotResult, Options, Planned,
    Provider, Reason, RecoverPoint, Renamer, Resumable, SessionFacts, Signals, TerminalEvent,
    TerminalID, TitleKind, Transcript, TranscriptWatcher, Trust, TurnStarts, VerdictAsk,
    apply_capability_env, direct_command, user_env,
};
use attn_harness::{Error, RawJson};
use attn_protocol::{Response, TranscriptActivityResult};
use attn_rt::golang::filepath;
use attn_rt::{CancelCtx, files};
use attn_transcript::transcript::{
    EventPage, Format, PageOptions, UsageSourceResolver, codex_version,
    find_codex_transcript_for_resume, resolve_codex_rollout_path,
};
use futures_util::future::{BoxFuture, ready};

use super::caller::{SHARED_PROFILE_ENV, THREAD_ENV};
use super::cli::{build_args, build_env};
use super::instructions::run_session_instructions;
use super::shared::{CodexShared, Launching};
use super::transcript::{self, shows_folder_trust_question};
use super::trust::{FolderTrusts, codex_home};
use super::versions::{UPDATE_CHECK_INTERVAL, UPDATE_CHECK_KIND};
use super::{hidden, models, oneshot};
use crate::{marks, server};

pub const CODEX_ID: &str = "codex";
const OWNER: &str = "codex-shared";
const CODEX_DISPLAY_NAME: &str = "Codex";
pub const CODEX_DEFAULT_EXECUTABLE: &str = "codex";
pub const CODEX_EXECUTABLE_ENV_VAR: &str = "ATTN_CODEX_EXECUTABLE";
pub const CODEX_SERVER_TERMINAL_PREFIX: &str = "codex-server-";

pub fn codex_server_terminal(profile: &str) -> TerminalID {
    server::terminal_id(CODEX_SERVER_TERMINAL_PREFIX, profile)
}

pub fn harness() -> Harness {
    Harness {
        id: CODEX_ID.into(),
        display_name: CODEX_DISPLAY_NAME.into(),
        logo: marks::codex(),
        provider: Some(Provider {
            id: "openai".into(),
            name: "ChatGPT".into(),
            logo: marks::openai(),
        }),
        skill_dirs: Some(Arc::new(|_, home| {
            Ok(vec![filepath::join(&[home, ".agents", "skills"])])
        })),
        ..Harness::default()
    }
}

pub fn facts() -> AdapterFacts {
    let model = |model: &str, effort: &str| ModelChoice {
        model: model.into(),
        effort: effort.into(),
    };
    let facts = AdapterFacts {
        options: Options {
            resume: true,
            yolo: true,
            auto_approve: true,
            automation_executable: false,
            initial_prompt: true,
            launch_instructions: true,
            model_pin: true,
            effort_pin: true,
            context_cap: true,
            picker: true,
            ..Options::default()
        },
        executable: Executable {
            default: CODEX_DEFAULT_EXECUTABLE.into(),
            env: CODEX_EXECUTABLE_ENV_VAR.into(),
            own: String::new(),
        },
        tiers: BTreeMap::from([
            (LIGHT, model("gpt-6-luna", "low")),
            (STANDARD, model("gpt-6.1-terra", "")),
            (DEEP, model("gpt-6.1-sol", "")),
        ]),
        signals: Signals {
            turn_starts: TurnStarts::Reported,
            heartbeat: Duration::from_millis(500),
            reviewer_dwell: Duration::from_secs(60),
            reports_tools: true,
            confirms_first_turn: true,
            titles: Some(TitleKind::Codex),
            stops_readable: true,
            stops_classified: true,
            forgets_recovered_claim: true,
            ..Signals::default()
        },
        model_discovery: true,
        activity: true,
        agent_tools: true,
        conversation_is_session: true,
        server_terminal: Some(Arc::new(codex_server_terminal)),
        caller: CallerEnv {
            scope: SHARED_PROFILE_ENV.into(),
            conversation: THREAD_ENV.into(),
        },
        ..AdapterFacts::default()
    };
    apply_capability_env(CODEX_ID, facts)
}

#[derive(Clone)]
pub struct CodexHarness {
    host: Arc<dyn Host>,
    pub(super) shared: Arc<CodexShared>,
    trusts: FolderTrusts,
}

pub fn new(host: &dyn Fn(&str) -> Arc<dyn Host>) -> Arc<dyn Adapter> {
    Arc::new(CodexHarness::new(host(OWNER)))
}

impl CodexHarness {
    pub fn new(host: Arc<dyn Host>) -> CodexHarness {
        let harness = CodexHarness {
            shared: CodexShared::new(host.clone()),
            trusts: FolderTrusts::default(),
            host,
        };
        harness.register_commands();
        harness
    }

    fn register_commands(&self) {
        self.on_app_command("restart_shared_codex", |shared, _, message| {
            Box::pin(async move { shared.restart_from_app(&message).await })
        });
        self.on_app_command("install_codex_update", |shared, profile, message| {
            Box::pin(async move { shared.install_update_from_app(profile, &message).await })
        });
        self.on_socket_command("codex_status", |shared, _, message| {
            Box::pin(async move { shared.answer_codex_status(&message).await })
        });
        self.on_socket_command("codex_machines", |shared, ctx, message| {
            Box::pin(async move { shared.answer_codex_machines(&ctx, &message).await })
        });
        self.on_socket_command("codex_machine", |shared, ctx, message| {
            Box::pin(async move { shared.answer_codex_machine(&ctx, &message).await })
        });
        self.on_socket_command("restart_shared_codex", |shared, _, message| {
            Box::pin(async move { shared.answer_restart(&message).await })
        });
        let host = self.host.clone();
        let ask = move |ctx: CancelCtx, caller: Caller, args: SessionInstructionsArgs| {
            let host = host.clone();
            async move { run_session_instructions(&*host, &ctx, &caller, &args).await }
        };
        self.host
            .register_catalog_command("session instructions", command::typed(ask));
    }

    fn on_app_command(
        &self,
        command: &str,
        answer: fn(Arc<CodexShared>, String, RawJson) -> attn_rt::BoxFuture<Option<RawJson>>,
    ) {
        let shared = self.shared.clone();
        let handler = Arc::new(move |profile, message| answer(shared.clone(), profile, message));
        self.host.register_client_command(command, true, handler);
    }

    fn on_socket_command(
        &self,
        command: &str,
        answer: fn(Arc<CodexShared>, CancelCtx, RawJson) -> attn_rt::BoxFuture<Response>,
    ) {
        let shared = self.shared.clone();
        let handler = Arc::new(move |ctx, message| answer(shared.clone(), ctx, message));
        self.host.register_socket_command(command, handler);
    }

    async fn launch_command(&self, req: LaunchRequest) -> Result<Command, Error> {
        let (host, shared) = (&*self.host, &self.shared);
        if !req.unattended.is_zero() {
            self.trusts
                .refuse_unknown(host, &req.dir, req.trusted_folder)
                .await?;
        }
        shared.admit(&req.profile, &req.conversation)?;
        if !req.conversation.is_empty() {
            shared.restore(&req.profile, &req.conversation).await?;
        }
        let configured = match req.executable.is_empty() {
            true => host.setting(&CODEX_TERMINAL_EXECUTABLE).await.trim().into(),
            false => req.executable.clone(),
        };
        let launching = Launching {
            terminal: &req.terminal,
            dir: &req.dir,
            profile: &req.profile,
            user_trusts: req.trusted_folder,
            configured: &configured,
        };
        let launch = match req.reason {
            Reason::Reload => shared.relaunch(launching).await?,
            _ => shared.prepare_launch(launching).await?,
        };
        let executable = launch.executable;
        let program = match executable.is_empty() {
            true => CODEX_DEFAULT_EXECUTABLE,
            false => &executable,
        };
        let attn = files::outside(active_attn_executable).await;
        let env = build_env(&req, host.daemon_socket(), &attn);
        let args = build_args(program, &req.normalize(&facts()), &launch.remote);
        let command = direct_command(CODEX_EXECUTABLE_ENV_VAR, &executable, &args, &env);
        Ok(Command {
            executable,
            title_signals: facts().signals.titles,
            ..command
        })
    }

    async fn resumable(&self) -> Resumable {
        let home = codex_home(&user_env(&*self.host).await);
        Arc::new(move |fs, id| {
            !id.trim().is_empty() && !find_codex_transcript_for_resume(fs, &home, id).is_empty()
        })
    }

    async fn transcript_of(&self, conversation: &ConversationRef) -> String {
        let (path, id) = (&conversation.path, conversation.id.trim());
        if !path.is_empty() {
            let path = path.clone();
            return files::outside(move |fs| resolve_codex_rollout_path(fs, &path)).await;
        }
        if id.is_empty() || !facts().signals.stops_readable {
            return String::new();
        }
        let (home, id) = (codex_home(&user_env(&*self.host).await), id.to_string());
        let found = files::outside(move |fs| find_codex_transcript_for_resume(fs, &home, &id));
        found.await.trim().into()
    }
}

impl Adapter for CodexHarness {
    fn facts(&self) -> AdapterFacts {
        facts()
    }

    fn health<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, Health> {
        Box::pin(async move {
            let named = facts().executable;
            self.host
                .executable_health(CODEX_ID, Kind::Terminal, &named, true)
                .await
        })
    }

    fn models<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        _: &'a str,
        _: bool,
    ) -> BoxFuture<'a, Result<Models, Error>> {
        Box::pin(models::models(&*self.host, ctx))
    }

    fn plan(&self, req: &LaunchRequest) -> Result<Planned, Error> {
        Ok(Planned {
            lifetime: Lifetime::InServer,
            conversation: match &req.conversation[..] {
                "" => LaunchConversation::Cleared,
                resumed => LaunchConversation::is(resumed),
            },
        })
    }

    fn launch<'a>(
        &'a self,
        _: &'a CancelCtx,
        req: LaunchRequest,
    ) -> BoxFuture<'a, Result<Command, Error>> {
        Box::pin(self.launch_command(req))
    }

    fn conversation(&self, session: &SessionFacts) -> Box<dyn Conversation> {
        hidden::conversation(&self.shared, session.clone())
    }

    fn end<'a>(&'a self, _: &'a CancelCtx, ending: Ending) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let Ending {
                session,
                profile,
                released,
                keeps_log: _,
            } = ending;
            self.shared
                .session_closed(&session, &profile, &released)
                .await;
        })
    }

    fn terminal<'a>(&'a self, terminal: &'a str, event: TerminalEvent) -> BoxFuture<'a, ()> {
        let shared = &self.shared;
        Box::pin(async move {
            match event {
                TerminalEvent::Exited(exited) => shared.terminal_exited(terminal, exited).await,
                TerminalEvent::Dropped => shared.terminal_dropped(terminal).await,
                TerminalEvent::Handed { profile } => {
                    shared.terminal_moved(terminal, &profile).await;
                }
                TerminalEvent::Working { session } => shared.check_working_soon(&session).await,
                TerminalEvent::Restarting => shared.retire_connections(terminal).await,
                TerminalEvent::Started { .. } => {}
            }
        })
    }

    fn start<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, Result<(), Error>> {
        let shared = self.shared.clone();
        let check = Arc::new(move |ctx| -> attn_rt::BoxFuture<Result<(), Error>> {
            let shared = shared.clone();
            Box::pin(async move { shared.run_update_check(&ctx).await })
        });
        let (kind, interval) = (UPDATE_CHECK_KIND, UPDATE_CHECK_INTERVAL);
        let enqueue = self.host.register_cron(kind, interval, true, check);
        self.shared.check_updates_with(enqueue);
        Box::pin(ready(Ok(())))
    }

    fn recover<'a>(&'a self, ctx: &'a CancelCtx, point: RecoverPoint) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            match point {
                RecoverPoint::Processes => self.shared.recover_processes(ctx).await,
                RecoverPoint::Views => self.shared.recover_views(ctx).await,
                RecoverPoint::Monitors => {}
            }
        })
    }

    fn setting_changed<'a>(&'a self, key: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(self.shared.setting_changed(key))
    }

    fn released<'a>(&'a self, profile: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(server::release_if_idle(&self.shared, profile))
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(self.shared.close())
    }

    fn conversations(&self) -> Arc<dyn ConversationStore> {
        Arc::new(self.clone())
    }

    fn trust(&self) -> Option<&dyn Trust> {
        Some(self)
    }

    fn renamer(&self) -> Option<&dyn Renamer> {
        Some(self)
    }

    fn caller_resolver(&self) -> Option<&dyn CallerResolver> {
        Some(self)
    }

    fn transcript(&self) -> Option<&dyn Transcript> {
        Some(self)
    }

    fn one_shot(&self) -> Option<Arc<dyn OneShot>> {
        Some(Arc::new(self.clone()))
    }

    fn folder_trust_reader(&self) -> Option<&dyn FolderTrustReader> {
        Some(self)
    }
}

impl Trust for CodexHarness {
    fn trust_folder<'a>(&'a self, dir: &'a str) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(self.trusts.trust(&*self.host, dir))
    }
}

impl Renamer for CodexHarness {
    fn rename<'a>(&'a self, session: &'a str, label: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(self.shared.renamed(session, label))
    }
}

impl FolderTrustReader for CodexHarness {
    fn shows_folder_trust_question(&self, screen: &str) -> bool {
        shows_folder_trust_question(screen)
    }
}

impl OneShot for CodexHarness {
    fn run<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        req: OneShotRequest,
    ) -> BoxFuture<'a, Result<OneShotResult, OneShotFailure>> {
        Box::pin(async move {
            let socket = self.shared.running_socket(&req.profile);
            oneshot::run_one_shot(&*self.host, &socket, ctx, req).await
        })
    }
}

impl Transcript for CodexHarness {
    fn format(&self) -> Format {
        transcript::FORMAT
    }

    fn watcher(&self) -> Option<Box<dyn TranscriptWatcher>> {
        let shared = self.shared.clone();
        transcript::watcher(Arc::new(move |turn| shared.took_own_interrupt(turn)))
    }

    fn usage_sources(&self, root: &str) -> Option<Box<dyn UsageSourceResolver>> {
        Some(transcript::usage_sources(root))
    }

    fn last_assistant<'a>(
        &'a self,
        _: &'a CancelCtx,
        path: &'a str,
        max: usize,
        _: &'a VerdictAsk,
    ) -> BoxFuture<'a, Result<AssistantReply, Error>> {
        Box::pin(transcript::last_assistant(path, max))
    }
}

impl ConversationStore for CodexHarness {
    fn check<'a>(
        &'a self,
        _: &'a CancelCtx,
        refs: &'a [ConversationRef],
    ) -> BoxFuture<'a, HashMap<ConversationRef, Availability>> {
        Box::pin(async move {
            let resumable = self.resumable().await;
            self.host.files().check(refs, resumable).await
        })
    }

    fn prepare<'a>(
        &'a self,
        _: &'a CancelCtx,
        conversation: &'a ConversationRef,
    ) -> BoxFuture<'a, Result<bool, Error>> {
        Box::pin(async move {
            let ConversationRef { profile, id, .. } = conversation;
            self.shared.restore(profile, id).await?;
            let resumable = self.resumable().await;
            Ok(self.host.files().ready(conversation, resumable).await)
        })
    }

    fn admit<'a>(&'a self, conversation: &'a ConversationRef) -> BoxFuture<'a, Result<(), Error>> {
        let admitted = self.shared.admit(&conversation.profile, &conversation.id);
        Box::pin(ready(admitted))
    }

    fn page<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        conversation: &'a ConversationRef,
        options: PageOptions<'a>,
    ) -> BoxFuture<'a, Result<EventPage, Error>> {
        self.host.files().page(ctx, conversation, options)
    }

    fn last_reply<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        conversation: &'a ConversationRef,
        max: usize,
    ) -> BoxFuture<'a, Result<String, Error>> {
        self.host.files().last_reply(ctx, conversation, max)
    }

    fn window<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        conversation: &'a ConversationRef,
    ) -> BoxFuture<'a, (AssistantWindow, bool)> {
        self.host.files().window(ctx, conversation)
    }

    fn activity<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        conversation: &'a ConversationRef,
        kind: &'a str,
        cursor: &'a str,
    ) -> BoxFuture<'a, Result<TranscriptActivityResult, Error>> {
        self.host.files().activity(ctx, conversation, kind, cursor)
    }

    fn version<'a>(&'a self, conversation: &'a ConversationRef) -> BoxFuture<'a, String> {
        Box::pin(async move {
            let path = self.host.files().path(conversation).await;
            match path.is_empty() {
                true => String::new(),
                false => files::outside(move |fs| codex_version(fs, &path)).await,
            }
        })
    }

    fn locate<'a>(&'a self, conversation: &'a ConversationRef) -> BoxFuture<'a, String> {
        Box::pin(self.transcript_of(conversation))
    }

    fn id_from_path(&self, _: &str) -> String {
        String::new()
    }
}
