use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};

use attn_harness::Named;
use attn_harness::harness::{Lifetime, SessionFacts};
use attn_protocol::{Session, SessionID};
use attn_rt::pausepoint;
use attn_session_monitor::{Evidence, Launch, Monitor, PullRequest, Registry, Start, View};

use crate::host::MonitorHost;
use crate::prelude::*;
use attnd_base::monitor::decode_pending;
use attnd_base::monitor::starts::with_seed;
use attnd_base::pausepoints;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    pub(crate) fn monitor_registry(self: &Arc<Self>) -> &Arc<Registry> {
        self.monitors.index.registry.get_or_init(|| {
            let daemon: Weak<Daemon> = Arc::downgrade(self);
            let host = MonitorHost {
                daemon,
                life: self.life.clone(),
                clock: self.clock.clone(),
                debug: self.debug_logging,
            };
            Registry::new(Arc::new(host))
        })
    }

    pub(crate) async fn start_session_monitor(
        self: &Arc<Self>,
        session: &str,
    ) -> Option<Arc<Monitor>> {
        self.start_session_monitor_from(session, "", None, None)
            .await
    }

    pub(crate) async fn start_session_monitor_with_record(
        self: &Arc<Self>,
        session: &str,
        launch: Launch,
    ) -> Option<Arc<Monitor>> {
        self.start_session_monitor_from(session, "", None, Some(&launch))
            .await
    }

    pub(crate) async fn start_session_monitor_seeded(
        self: &Arc<Self>,
        seed: &Session,
        fresh: Evidence,
    ) -> Option<Arc<Monitor>> {
        let monitor = self.start_session_monitor(seed.id.as_str()).await?;
        let launch = with_seed(self.monitor_launch(seed.id.as_str()).await, seed);
        monitor.restart(launch, fresh).await;
        Some(monitor)
    }

    /// Starts the session's monitor, or goes on with the one that it has. The previous session's monitor may be the same.
    pub(crate) async fn start_session_monitor_from(
        self: &Arc<Self>,
        session: &str,
        previous: &str,
        candidate: Option<&Arc<Monitor>>,
        seed: Option<&Launch>,
    ) -> Option<Arc<Monitor>> {
        loop {
            if !self.session_host(session).await.is_empty() {
                return None;
            }
            let anchor = self.monitor_anchor(session).await;
            let linked = anchor.is_some();
            let terminal = match anchor.filter(|anchor| !anchor.is_empty()) {
                Some(anchor) => anchor,
                None => self.primary_terminal(session).await,
            };
            if terminal.is_empty() {
                return None;
            }
            let starting = Starting {
                conversation: self
                    .store
                    .across_profiles("reads the session's bound conversation when starting monitor")
                    .session_conversation(session)
                    .await
                    .native_id,
                before: self.session_monitor(previous),
                session,
                previous,
                candidate,
                seed,
                terminal,
                linked,
            };
            if let Some(monitor) = self.start_monitor(&starting).await {
                self.settle_started_monitor(&starting, &monitor).await;
                return Some(monitor);
            }
        }
    }

    /// None when the session got another monitor meanwhile.
    async fn start_monitor(self: &Arc<Self>, starting: &Starting<'_>) -> Option<Arc<Monitor>> {
        let Starting {
            session,
            candidate,
            seed,
            ..
        } = *starting;
        let index = &self.monitors.index;
        let registry = self.monitor_registry();
        let bound = {
            let _policy = index.policy.lock().await;
            let bound = index.monitor(session);
            let start = self.monitor_start(starting).await;
            if registry.reuse(bound.as_ref(), start).await {
                return bound;
            }
            bound
        };
        if let Some(bound) = &bound {
            bound.stop().await;
        }
        let stored = match candidate.is_some() || seed.is_some() {
            true => self.stored_runtime_view(session).await,
            false => None,
        };
        pausepoint::at(pausepoints::MONITOR_START_BINDING).await;
        let monitor = {
            let _policy = index.policy.lock().await;
            let current = index.monitor(session);
            let same = match (&current, &bound) {
                (Some(current), Some(bound)) => Arc::ptr_eq(current, bound),
                (None, None) => true,
                _ => false,
            };
            if !same {
                return None;
            }
            let links = Arc::new(self.recorded_links(session).await);
            let copied = self.copied_session(session).await;
            let mut start = self.monitor_start(starting).await;
            let baseline =
                (candidate.is_some() || seed.is_some()).then(|| stored.unwrap_or_default());
            start.saved = baseline.clone();
            let is_candidate = candidate.is_some();
            let index = index.clone();
            let (id, previous) = (session.to_string(), starting.previous.to_string());
            start.on_start = Some(Box::new(move |monitor: &Arc<Monitor>, initial: View| {
                let mut committed = baseline.unwrap_or_else(|| initial.clone());
                committed.record.pull_requests = links;
                let snapshot = match is_candidate {
                    true => committed.clone(),
                    false => initial,
                };
                index.bind(&id, Some(monitor.clone()), committed, snapshot, copied);
                if previous != id {
                    index.unbind_moved(&previous, monitor);
                }
            }));
            registry.start(bound.as_ref(), start).await
        };
        if candidate.is_some() {
            pausepoint::at(pausepoints::CONVERSATION_CANDIDATE_START).await;
        }
        Some(monitor)
    }

    async fn monitor_start(self: &Arc<Self>, starting: &Starting<'_>) -> Start {
        let Starting {
            session,
            candidate,
            seed,
            ..
        } = *starting;
        let goes_on = match (candidate, &starting.before) {
            (Some(candidate), Some(before)) => Arc::ptr_eq(candidate, before),
            _ => false,
        };
        let sources = self.monitor_policy_sources().await;
        let (d, id) = (self.clone(), session.to_string());
        let launch: attn_rt::BoxFuture<Launch> = match seed.cloned() {
            Some(seed) => Box::pin(async move { seed }),
            None => Box::pin(async move { d.monitor_launch(&id).await }),
        };
        Start {
            session: SessionID::new(session),
            terminal: starting.terminal.clone(),
            conversation: starting.conversation.clone(),
            linked: starting.linked,
            candidate: candidate.cloned(),
            saved: None,
            fresh_cost: candidate.is_some() && !goes_on,
            launch,
            policy: self.monitor_policy_from(&sources, session).await,
            on_start: None,
        }
    }

    async fn settle_started_monitor(
        self: &Arc<Self>,
        starting: &Starting<'_>,
        monitor: &Arc<Monitor>,
    ) {
        let session = starting.session;
        monitor.set_terminals(
            session,
            self.terminals
                .of(session)
                .into_iter()
                .map(attn_protocol::TerminalID::new)
                .collect(),
        );
        self.report_terminal_title(session).await;
        let driver = monitor.run_record();
        if !driver.id.is_empty() && driver.route.is_empty() {
            let kind = self.kind_of(session).await;
            let facts = SessionFacts {
                run: driver.id.clone(),
                run_owner: driver.owner.clone(),
                ..SessionFacts::new(SessionID::new(session), self.agent_of(session).await, kind)
            };
            if let Some(route) = self.run_route(&facts) {
                monitor
                    .resolve_route(&driver.owner, &driver.id, &route)
                    .await;
            }
        }
        monitor.arm().await;
        self.sync_monitor_conversation(session).await;
        let before = starting.before.as_ref();
        let before = before.filter(|before| !Arc::ptr_eq(before, monitor));
        if let Some(before) = before.filter(|_| starting.candidate.is_none()) {
            monitor.take_user_submit(before);
        }
    }

    pub(crate) async fn stored_runtime_view(&self, id: &str) -> Option<View> {
        let mut loaded = self
            .store
            .load_runtime_record(id)
            .await
            .filter(|loaded| loaded.session_known)?;
        loaded.record.conversation = loaded.bound_conversation;
        loaded.record.pull_requests = Arc::new(self.recorded_links(id).await);
        Some(View {
            cost_initialized: loaded.cost.initialized,
            cost: Arc::new(loaded.cost.source_totals()),
            record: loaded.record,
            ..View::default()
        })
    }

    pub(crate) async fn monitor_launch(&self, id: &str) -> Launch {
        let Some(mut loaded) = self
            .store
            .load_runtime_record(id)
            .await
            .filter(|loaded| loaded.session_known)
        else {
            return Launch::default();
        };
        self.monitors.index.note_kind(id, &loaded.kind);
        let lifetime = Lifetime::read(&loaded.session_lifetime).unwrap_or(Lifetime::InTerminal);
        let lifetime = self.effective_lifetime(&loaded.agent, &loaded.kind, lifetime);
        loaded.record.conversation = loaded.bound_conversation;
        Launch {
            known: true,
            agent: loaded.agent,
            profile: loaded.profile_id,
            lifetime: Some(lifetime),
            started_at: loaded.started_at,
            directory: loaded.directory,
            record: loaded.record,
            cost: loaded.cost,
            pending_conversations: decode_pending(&loaded.pending_conversations),
        }
    }

    pub(crate) async fn forget_monitor(&self, session: &str) {
        self.conversations.compactions.forget(session);
        let index = &self.monitors.index;
        let monitor = index.monitor(session);
        if let Some(monitor) = &monitor {
            monitor.forget().await;
        }
        let binding = {
            let _policy = index.policy.lock().await;
            index.unbind(session)
        };
        let late = binding.and_then(|binding| binding.monitor.clone());
        let known = |late: &Arc<Monitor>| {
            monitor
                .as_ref()
                .is_some_and(|known| Arc::ptr_eq(known, late))
        };
        if let Some(late) = late.filter(|late| !known(late)) {
            late.forget().await;
        }
    }

    pub(crate) fn kick_monitor_terminals(self: &Arc<Self>) {
        let dirty = &self.monitors.terminals_dirty;
        if dirty.swap(true, Ordering::SeqCst) {
            return;
        }
        let d = self.clone();
        self.life.go("pushMonitorTerminals", async move {
            d.monitors.terminals_dirty.store(false, Ordering::SeqCst);
            for (session, monitor) in d.monitors.index.each() {
                let copied = d.monitors.index.copied(session.as_str());
                if copied
                    && d.store
                        .across_profiles("forgets monitors of closed copied sessions")
                        .session(session.as_str())
                        .await
                        .is_none()
                {
                    if monitor.pending_conversation().is_none() {
                        d.forget_monitor(session.as_str()).await;
                    }
                    continue;
                }
                monitor.set_terminals(
                    session.as_str(),
                    d.terminals
                        .of(session.as_str())
                        .into_iter()
                        .map(attn_protocol::TerminalID::new)
                        .collect(),
                );
            }
        });
    }

    pub(crate) async fn recorded_links(&self, session: &str) -> BTreeMap<String, PullRequest> {
        let records = self.store.session_pull_requests(session).await;
        let links = records.into_iter().map(|record| {
            let link = PullRequest {
                repository: record.repository,
                number: record.number,
                url: record.url,
                ..PullRequest::default()
            };
            (record.pr_id, link)
        });
        links.collect()
    }
}

/// What a monitor is started from.
struct Starting<'a> {
    session: &'a str,
    /// The session that the candidate or the terminal was of.
    previous: &'a str,
    before: Option<Arc<Monitor>>,
    candidate: Option<&'a Arc<Monitor>>,
    seed: Option<&'a Launch>,
    terminal: attn_protocol::TerminalID,
    conversation: String,
    linked: bool,
}
