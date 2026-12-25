use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use attn_foundation::setting;
use attn_harness::harness::Kind;
use attn_harness::headless;
use attn_protocol::SessionID;
use attn_session_monitor::{AutoSettleSettings, Policy};
use attn_store::session_label_is_placeholder;

use super::reactions::SESSION_RENAMED;
use super::title::auto_titles_enabled;
use crate::daemon::facts::BOT_CHANGED;
use crate::daemon::{Daemon, Features};

/// What the policies of all sessions are made from, read once for as many as are asked.
pub(crate) struct PolicySources {
    chiefs: HashMap<String, SessionID>,
    crew_bound: HashSet<SessionID>,
    bots: HashSet<SessionID>,
    routines: HashSet<SessionID>,
    auto_settle: AutoSettleSettings,
    headless: bool,
    titles: bool,
    quiet: bool,
    replays: bool,
}

pub(super) fn register(f: &mut Features) {
    f.setting_changed(
        [
            &setting::AUTO_SETTLE_ENABLED,
            &setting::AUTO_SETTLE_ARM_SECONDS,
            &setting::AUTO_SETTLE_COUNTDOWN_SECONDS,
            &setting::HEADLESS_TASKS_ENABLED,
            &setting::QUEUE_QUIET_NOTIFICATIONS,
            &setting::QUEUE_MODE_ENABLED,
            &setting::STATE_REPLAY_ENABLED,
        ],
        |d, _| async move {
            d.push_monitor_policies().await;
        },
    );
    f.setting_changed([&setting::AUTO_SETTLE_ENABLED], |d, change| async move {
        match setting::parse_bool(&change.value) {
            true => d.arm_auto_settle_for_running_sessions(),
            false => d.cancel_all_auto_settle().await,
        }
    });
    let changes = [
        SESSION_RENAMED,
        "crew.bound",
        "crew.released",
        "crew.updated",
        BOT_CHANGED,
    ];
    f.reactions.on(changes, |d, _| async move {
        let pushed = d.clone().push_monitor_policies();
        d.life.go("pushMonitorPolicies", pushed);
    });
}

impl Daemon {
    pub(crate) async fn monitor_policy_sources(&self) -> PolicySources {
        let bots = self.store.all_bots().await.unwrap_or_default();
        let routines = self.store.routine_chats().await.unwrap_or_default();
        PolicySources {
            chiefs: self.profile_chiefs().await,
            crew_bound: self.crew_bound_sessions().await,
            bots: bots.into_iter().map(|bot| bot.session_id).collect(),
            routines: routines.into_iter().map(|chat| chat.session).collect(),
            auto_settle: self.auto_settle_settings(),
            headless: headless::enabled(),
            titles: auto_titles_enabled(),
            quiet: self.quiet_notifications(),
            replays: self.on(&setting::STATE_REPLAY_ENABLED),
        }
    }

    pub(crate) async fn monitor_policy_from(
        &self,
        sources: &PolicySources,
        session: &str,
    ) -> Policy {
        let bot = sources.bots.contains(session);
        let policy = Policy {
            auto_settle: sources.auto_settle.clone(),
            headless: sources.headless,
            quiet_notifications: sources.quiet && !bot,
            replays_states: sources.replays,
            crew_bound: sources.crew_bound.contains(session),
            bot,
            routine: sources.routines.contains(session),
            ..Policy::default()
        };
        let Some(row) = self.store.session(session).await else {
            return Policy {
                signals: self.signals_of("", Kind::Terminal),
                ..policy
            };
        };
        self.monitors.index.note_kind(session, &row.kind);
        let chief = sources.chiefs.get(&row.profile_id);
        let titles_allowed = sources.titles
            && !policy.crew_bound
            && self
                .store
                .session_labels(session)
                .await
                .user_label
                .is_empty()
            && session_label_is_placeholder(&row.label, &row.directory, session);
        Policy {
            signals: self.signals_of(&row.agent, Kind::read(&row.kind).unwrap_or(Kind::Terminal)),
            chief_of_staff: !row.profile_id.is_empty()
                && chief.is_some_and(|chief| chief == session),
            titles_allowed,
            ..policy
        }
    }

    pub(crate) async fn push_monitor_policy(&self, session: &str) {
        let _policy = self.monitors.index.policy.lock().await;
        if let Some(monitor) = self.session_monitor(session) {
            let sources = self.monitor_policy_sources().await;
            monitor.set_policy(self.monitor_policy_from(&sources, session).await);
        }
    }

    pub(crate) async fn push_monitor_policies(self: Arc<Self>) {
        let index = &self.monitors.index;
        let _policy = index.policy.lock().await;
        let monitors = index.each();
        if monitors.is_empty() {
            return;
        }
        let sources = self.monitor_policy_sources().await;
        for (session, monitor) in monitors {
            monitor.set_policy(self.monitor_policy_from(&sources, &session).await);
        }
    }
}
