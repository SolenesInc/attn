//! The monitors of the sessions, which attn_session_monitor converts. This daemon starts shells only, so its host answers
//! for a session without a harness, and the store keeps no more of a view than its state.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};
use std::time::Duration;

use attn_foundation::logging::Logger;
use attn_git::git::BranchInfo;
use attn_harness::harness::{
    Adapter, AdapterFacts, Command, Conversation, ConversationRef, ConversationStore, Ending,
    Health, LaunchRequest, Models, Planned, RecoverPoint, SessionFacts, TerminalEvent, TerminalID,
    no_model_discovery, typed_conversation,
};
use attn_harness::{Error, sessionstate};
use attn_rt::{CancelCtx, Clock, KeyedGuard, KeyedLocks, Lifetime};
use attn_session_monitor::{
    After, ClassifyRequest, ConversationOutcome, Home, Host, Launch, Monitor, Policy, Registry,
    Run, Start, TitleError, View,
};
use futures_util::future::{BoxFuture, ready};
use parking_lot::Mutex;

use crate::daemon::Daemon;
use crate::garden::ViewLiveness;

const SHELL: &str = "shell";
const NO_HARNESS: &str = "a shell runs no harness";

pub struct Monitors {
    states: KeyedLocks<String>,
    registry: Arc<Registry>,
    known: Mutex<HashMap<String, Arc<Monitor>>>,
    /// Held while a monitor starts, so that a session gets one.
    starting: tokio::sync::Mutex<()>,
}

impl Monitors {
    pub fn new(daemon: Weak<Daemon>, life: Lifetime, clock: Clock, log: Arc<Logger>) -> Monitors {
        let host = MonitorHost {
            daemon,
            life,
            clock,
            log,
        };
        Monitors {
            states: KeyedLocks::default(),
            registry: Registry::new(Arc::new(host), None),
            known: Mutex::default(),
            starting: tokio::sync::Mutex::default(),
        }
    }

    pub fn registry(&self) -> &Arc<Registry> {
        &self.registry
    }

    /// Held while a session's state is read and written as one step.
    pub async fn lock_state(&self, session: String) -> KeyedGuard<String> {
        self.states.lock(session).await
    }

    pub fn of(&self, session: &str) -> Option<Arc<Monitor>> {
        self.known.lock().get(session).cloned()
    }

    pub fn each(&self) -> Vec<Arc<Monitor>> {
        self.known.lock().values().cloned().collect()
    }

    pub fn live_views(&self) -> HashMap<String, ViewLiveness> {
        let known = self.known.lock().clone();
        let views = known.into_iter().map(|(session, monitor)| {
            let (view, live) = monitor.live_view(&session);
            let state = view.state.state;
            (session, ViewLiveness { live, state })
        });
        views.collect()
    }

    /// Why the session is in the state that the store has. Empty when its monitor has not said.
    pub fn reason(&self, session: &str, state: &str) -> String {
        let seen = self.of(session).map(|monitor| monitor.snapshot().state);
        let seen = seen.filter(|seen| seen.state == state);
        seen.map(|seen| seen.reason).unwrap_or_default()
    }

    pub async fn forget(&self, session: &str) {
        let _starting = self.starting.lock().await;
        let monitor = self.known.lock().remove(session);
        if let Some(monitor) = monitor {
            monitor.forget().await;
        }
    }

    async fn start(&self, session: &str, terminal: &str, launch: Launch) -> Arc<Monitor> {
        let previous = self.of(session);
        if let Some(previous) = &previous {
            previous.stop().await;
        }
        let start = Start {
            session: session.into(),
            terminal: terminal.into(),
            conversation: String::new(),
            linked: false,
            candidate: None,
            saved: View::default(),
            fresh_cost: false,
            launch: Box::pin(ready(launch)),
            policy: Policy {
                signals: sessionstate::shell(),
                ..Policy::default()
            },
            on_start: None,
        };
        let monitor = self.registry.start(previous.as_ref(), start).await;
        self.known.lock().insert(session.into(), monitor.clone());
        monitor.arm().await;
        monitor
    }
}

impl Daemon {
    /// None for a session that is closed, and for one whose agent the Go daemon started.
    pub async fn session_monitor(&self, session: &str, terminal: &str) -> Option<Arc<Monitor>> {
        let monitors = &self.monitors;
        let _starting = monitors.starting.lock().await;
        if let Some(monitor) = monitors.of(session) {
            return Some(monitor);
        }
        let row = self.store.session(session).await?;
        let launch = Launch {
            known: true,
            agent: row.agent,
            profile: row.profile_id,
            directory: row.directory,
            state: row.state,
            ..Launch::default()
        };
        if launch.agent != SHELL {
            return None;
        }
        Some(monitors.start(session, terminal, launch).await)
    }

    /// Watches a shell that starts, about which nothing is known yet.
    pub async fn restart_session_monitor(&self, session: &str, terminal: &str, directory: &str) {
        let launch = Launch {
            known: true,
            agent: SHELL.into(),
            directory: directory.into(),
            state: "idle".into(),
            ..Launch::default()
        };
        let monitors = &self.monitors;
        let _starting = monitors.starting.lock().await;
        monitors.start(session, terminal, launch).await;
    }
}

struct MonitorHome {
    daemon: Weak<Daemon>,
    monitor: Weak<Monitor>,
    shown_reason: Mutex<String>,
}

impl Home for MonitorHome {
    fn apply_view(&self, view: View) -> BoxFuture<'_, (bool, After)> {
        Box::pin(async move {
            let (Some(d), Some(monitor)) = (self.daemon.upgrade(), self.monitor.upgrade()) else {
                return (false, None);
            };
            let reason = view.state.reason;
            let explained = *self.shown_reason.lock() != reason;
            let state = &view.state.state;
            let applied = d.publish_state(&monitor.session(), state, explained).await;
            if applied {
                *self.shown_reason.lock() = reason;
            }
            (applied, None)
        })
    }

    fn resolve_conversation(&self, _: View) -> BoxFuture<'_, ConversationOutcome> {
        Box::pin(ready(ConversationOutcome::default()))
    }
}

struct MonitorHost {
    daemon: Weak<Daemon>,
    life: Lifetime,
    clock: Clock,
    log: Arc<Logger>,
}

fn refused<'a, T: Send + 'a>() -> BoxFuture<'a, Result<T, Error>> {
    Box::pin(ready(Err(NO_HARNESS.into())))
}

impl Host for MonitorHost {
    fn life(&self) -> &Lifetime {
        &self.life
    }

    fn clock(&self) -> &Clock {
        &self.clock
    }

    fn log(&self, line: String) {
        self.log.info(&line);
    }

    fn debug(&self) -> bool {
        self.log.debug_enabled()
    }

    fn home_for(&self, monitor: Weak<Monitor>) -> Arc<dyn Home> {
        let daemon = self.daemon.clone();
        Arc::new(MonitorHome {
            daemon,
            monitor,
            shown_reason: Mutex::default(),
        })
    }

    fn classify<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: ClassifyRequest,
    ) -> BoxFuture<'a, Result<String, Error>> {
        refused()
    }

    fn read_branch<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a str,
    ) -> BoxFuture<'a, Result<BranchInfo, Error>> {
        refused()
    }

    fn read_screen<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a str,
    ) -> BoxFuture<'a, Result<String, Error>> {
        refused()
    }

    fn live_terminals<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, HashSet<TerminalID>> {
        Box::pin(ready(HashSet::new()))
    }

    fn view_owner(&self, terminal: &str) -> String {
        let daemon = self.daemon.upgrade();
        let shown = daemon.and_then(|d| d.terminals.showing(terminal));
        shown.unwrap_or_default()
    }

    fn input<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a str,
        _: &'a [u8],
    ) -> BoxFuture<'a, Result<(), Error>> {
        refused()
    }

    fn place_input<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a str,
        _: &'a [u8],
        _: Duration,
    ) -> BoxFuture<'a, Result<(), Error>> {
        refused()
    }

    fn conversation(&self, _: &SessionFacts) -> Box<dyn Conversation> {
        typed_conversation(Some(NO_HARNESS.into()))
    }

    fn locate_transcript(&self, _: ConversationRef) -> BoxFuture<'_, String> {
        Box::pin(ready(String::new()))
    }

    fn adapter(&self, _: &str, _: &str) -> Arc<dyn Adapter> {
        Arc::new(NoHarness)
    }

    fn note_key(&self, _: &str, _: Duration) {}

    fn last_key(&self, _: &str) -> Option<Duration> {
        None
    }

    fn enqueue_title<'a>(
        &'a self,
        _: &'a Arc<Monitor>,
        _: &'a str,
        _: &'a str,
    ) -> BoxFuture<'a, Result<(), TitleError>> {
        Box::pin(ready(Err(TitleError::NoRunner)))
    }

    fn conversation_applied<'a>(
        &'a self,
        _: &'a Arc<Monitor>,
        _: ConversationOutcome,
    ) -> BoxFuture<'a, ()> {
        Box::pin(ready(()))
    }

    fn run_ended<'a>(&'a self, monitor: &'a Arc<Monitor>, run: Run) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if let Some(d) = self.daemon.upgrade() {
                d.run_ended(&monitor.session(), run).await;
            }
        })
    }
}

struct NoHarness;

impl Adapter for NoHarness {
    fn facts(&self) -> AdapterFacts {
        AdapterFacts {
            signals: sessionstate::shell(),
            ..AdapterFacts::default()
        }
    }

    fn health<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, Health> {
        Box::pin(ready(Health::default()))
    }

    fn models<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a str,
        _: bool,
    ) -> BoxFuture<'a, Result<Models, Error>> {
        Box::pin(ready(Ok(no_model_discovery())))
    }

    fn plan(&self, _: &LaunchRequest) -> Result<Planned, Error> {
        Err(NO_HARNESS.into())
    }

    fn launch<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: LaunchRequest,
    ) -> BoxFuture<'a, Result<Command, Error>> {
        refused()
    }

    fn conversation(&self, _: &SessionFacts) -> Box<dyn Conversation> {
        typed_conversation(Some(NO_HARNESS.into()))
    }

    fn end<'a>(&'a self, _: &'a CancelCtx, _: Ending) -> BoxFuture<'a, ()> {
        Box::pin(ready(()))
    }

    fn terminal<'a>(&'a self, _: &'a str, _: TerminalEvent) -> BoxFuture<'a, ()> {
        Box::pin(ready(()))
    }

    fn start<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, Result<(), Error>> {
        refused()
    }

    fn recover<'a>(&'a self, _: &'a CancelCtx, _: RecoverPoint) -> BoxFuture<'a, ()> {
        Box::pin(ready(()))
    }

    fn setting_changed<'a>(&'a self, _: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(ready(()))
    }

    fn released<'a>(&'a self, _: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(ready(()))
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(ready(()))
    }

    fn conversations(&self) -> Arc<dyn ConversationStore> {
        unreachable!("{NO_HARNESS}")
    }
}
