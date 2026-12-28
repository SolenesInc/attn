use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use attn_foundation::modeltiers::{DEEP, LIGHT, STANDARD};
use attn_harness::Error;
use attn_harness::harness::{
    Adapter, AdapterFacts, AssistantWindow, Availability, Channel, Command, Conversation,
    ConversationRef, ConversationStore, Ending, Executable, FolderTrustReader, Harness, Health,
    Host, Installation, Keeper, Kind, LaunchConversation, LaunchRequest, Lifetime, ModelChoice,
    Models, OneShot, Options, Planned, Provider, Reach, RecoverPoint, Resumable, ScreenReader,
    SessionFacts, Signals, SpareStarter, TerminalEvent, TitleKind, Transcript, Trust, TurnStarts,
    apply_capability_env, resumed_or_terminal, user_env,
};
use attn_protocol::TranscriptActivityResult;
use attn_rt::golang::filepath;
use attn_rt::{CancelCtx, files};
use attn_transcript::transcript::{EventPage, PageOptions, claude_version, find_claude_transcript};
use futures_util::future::{BoxFuture, ready};

use super::claudemod::{CLAUDE_MOD_NOT_CONNECTED, ClaudeMod};
use super::cli::resume_session_id_from_transcript_path;
use super::mod_link::ClaudeConversation;
use super::models::DiscoveredCli;
use super::trust::{claude_config_path, trust_claude_folder};
use crate::marks;

pub const CLAUDE_ID: &str = "claude";
const CLAUDE_DISPLAY_NAME: &str = "Claude Code";
pub const CLAUDE_DEFAULT_EXECUTABLE: &str = "claude";
pub const CLAUDE_EXECUTABLE_ENV_VAR: &str = "ATTN_CLAUDE_EXECUTABLE";

/// Claude Code 2.1.332 binds ctrl+End to scroll:bottom. Its wheel scroll speeds up with the events' timing and drops the
/// first event after a turn, so equal wheel-downs left it 9 to 28 lines short in 3 of 3 runs on an Android phone.
const CLAUDE_SCROLL_TO_BOTTOM: &str = "\x1b[1;5F";

pub fn harness() -> Harness {
    Harness {
        id: CLAUDE_ID.into(),
        display_name: CLAUDE_DISPLAY_NAME.into(),
        logo: marks::claude(),
        provider: Some(Provider {
            id: "claude".into(),
            name: "Claude".into(),
            logo: marks::claude(),
        }),
        skill_dirs: Some(Arc::new(|_, home| {
            Ok(vec![filepath::join(&[home, ".claude", "skills"])])
        })),
        ..Harness::default()
    }
}

pub fn facts() -> AdapterFacts {
    let model = |model: &str| ModelChoice {
        model: model.into(),
        effort: String::new(),
    };
    let facts = AdapterFacts {
        options: Options {
            resume: true,
            yolo: true,
            auto_approve: true,
            automation_executable: true,
            initial_prompt: true,
            launch_instructions: true,
            model_pin: true,
            effort_pin: true,
            context_cap: true,
            picker: true,
            advisor: true,
            ..Options::default()
        },
        executable: Executable {
            default: CLAUDE_DEFAULT_EXECUTABLE.into(),
            env: CLAUDE_EXECUTABLE_ENV_VAR.into(),
            own: String::new(),
        },
        tiers: BTreeMap::from([
            (LIGHT, model("claude-haiku-5-5")),
            (STANDARD, model("claude-sonnet-5-6")),
            (DEEP, model("claude-opus-5-6")),
        ]),
        crew_model: "claude-fable-5-2".into(),
        signals: Signals {
            turn_starts: TurnStarts::Reported,
            heartbeat: Duration::from_millis(1500),
            reports_tools: true,
            reports_background_tasks: true,
            reports_steps: true,
            titles: Some(TitleKind::Claude),
            stops_readable: true,
            stops_classified: true,
            fork_start: "fork".into(),
            ..Signals::default()
        },
        model_discovery: true,
        activity: true,
        agent_tools: true,
        tool_images: true,
        conversation_is_session: true,
        scroll_to_bottom: CLAUDE_SCROLL_TO_BOTTOM.into(),
        ..AdapterFacts::default()
    };
    apply_capability_env(CLAUDE_ID, facts)
}

#[derive(Clone)]
pub struct ClaudeHarness {
    pub(super) host: Arc<dyn Host>,
    pub(super) link: Arc<ClaudeMod>,
    pub(super) cli: Arc<DiscoveredCli>,
}

impl ClaudeHarness {
    pub fn new(host: Arc<dyn Host>) -> ClaudeHarness {
        ClaudeHarness {
            link: ClaudeMod::new(host.clone()),
            cli: Arc::default(),
            host,
        }
    }
}

fn resumable() -> Resumable {
    Arc::new(|fs, id| !id.trim().is_empty() && !find_claude_transcript(fs, id).is_empty())
}

impl Adapter for ClaudeHarness {
    fn facts(&self) -> AdapterFacts {
        facts()
    }

    fn health<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, Health> {
        Box::pin(async move {
            let named = facts().executable;
            let host = &self.host;
            let mut health = host
                .executable_health(CLAUDE_ID, Kind::Terminal, &named, true)
                .await;
            let found = self.cli.health_of(&health.executable).await;
            if !found.is_empty() && health.installation == Installation::Installed {
                health.reason = found;
            }
            health
        })
    }

    fn models<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        _: &'a str,
        _: bool,
    ) -> BoxFuture<'a, Result<Models, Error>> {
        Box::pin(self.offered_models(ctx))
    }

    fn plan(&self, req: &LaunchRequest) -> Result<Planned, Error> {
        let picks = req.conversation.is_empty() && req.picker;
        Ok(Planned {
            lifetime: Lifetime::InTerminal,
            conversation: match picks {
                true => LaunchConversation::Cleared,
                false => resumed_or_terminal(req),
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
        Box::new(ClaudeConversation {
            host: self.host.clone(),
            link: self.link.clone(),
            facts: session.clone(),
        })
    }

    fn end<'a>(&'a self, _: &'a CancelCtx, _: Ending) -> BoxFuture<'a, ()> {
        Box::pin(ready(()))
    }

    fn terminal<'a>(&'a self, _: &'a str, _: TerminalEvent) -> BoxFuture<'a, ()> {
        Box::pin(ready(()))
    }

    fn start<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let served = self.link.serve().await;
            Ok(served.map_err(|err| format!("claude mod: live sessions take no input from attn, and new ones do not launch: {err}"))?)
        })
    }

    fn recover<'a>(&'a self, _: &'a CancelCtx, point: RecoverPoint) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if point == RecoverPoint::Monitors {
                self.link.expect_mods_to_reconnect().await;
            }
        })
    }

    fn setting_changed<'a>(&'a self, _: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(ready(()))
    }

    fn released<'a>(&'a self, _: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(ready(()))
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(self.link.close())
    }

    fn conversations(&self) -> Arc<dyn ConversationStore> {
        Arc::new(self.clone())
    }

    fn keeper(&self) -> Option<&dyn Keeper> {
        Some(self)
    }

    fn trust(&self) -> Option<&dyn Trust> {
        Some(self)
    }

    fn channel(&self) -> Option<&dyn Channel> {
        Some(self)
    }

    fn transcript(&self) -> Option<&dyn Transcript> {
        Some(self)
    }

    fn one_shot(&self) -> Option<Arc<dyn OneShot>> {
        Some(Arc::new(self.clone()))
    }

    fn spare_starter(&self) -> Option<&dyn SpareStarter> {
        Some(self)
    }

    fn folder_trust_reader(&self) -> Option<&dyn FolderTrustReader> {
        Some(self)
    }

    fn screen_reader(&self) -> Option<&dyn ScreenReader> {
        Some(self)
    }
}

impl Channel for ClaudeHarness {
    fn reach<'a>(&'a self, _: &'a CancelCtx, session: &'a SessionFacts) -> BoxFuture<'a, Reach> {
        let up = self.link.reachable(&session.terminal);
        let reason = match up {
            true => String::new(),
            false => CLAUDE_MOD_NOT_CONNECTED.into(),
        };
        Box::pin(ready(Reach { up, reason }))
    }
}

impl Trust for ClaudeHarness {
    fn trust_folder<'a>(&'a self, dir: &'a str) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let config = claude_config_path(&user_env(&*self.host).await);
            trust_claude_folder(config, dir.into()).await
        })
    }
}

impl ConversationStore for ClaudeHarness {
    fn check<'a>(
        &'a self,
        _: &'a CancelCtx,
        refs: &'a [ConversationRef],
    ) -> BoxFuture<'a, HashMap<ConversationRef, Availability>> {
        self.host.files().check(refs, resumable())
    }

    fn prepare<'a>(
        &'a self,
        _: &'a CancelCtx,
        conversation: &'a ConversationRef,
    ) -> BoxFuture<'a, Result<bool, Error>> {
        let files = self.host.files();
        Box::pin(async move { Ok(files.ready(conversation, resumable()).await) })
    }

    fn admit<'a>(&'a self, _: &'a ConversationRef) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(ready(Ok(())))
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
                false => files::outside(move |fs| claude_version(fs, &path)).await,
            }
        })
    }

    fn locate<'a>(&'a self, conversation: &'a ConversationRef) -> BoxFuture<'a, String> {
        Box::pin(async move {
            if !conversation.path.is_empty() {
                return conversation.path.clone();
            }
            let id = conversation.id.trim().to_string();
            if id.is_empty() || !facts().signals.stops_readable {
                return String::new();
            }
            let found = files::outside(move |fs| find_claude_transcript(fs, &id)).await;
            found.trim().into()
        })
    }

    fn id_from_path(&self, path: &str) -> String {
        resume_session_id_from_transcript_path(path)
    }
}
