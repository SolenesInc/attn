//! What the user's login shell puts in the environment. The daemon runs the shell once, and what a launch starts waits for it.

use std::sync::Arc;
use std::time::Duration;

use attn_foundation::protocol::AGENT_SHELL;
use attn_machine::login_shell::SHELL_ENV_TIMEOUT;
use attn_machine::supervise;
use attn_protocol::NotificationSeverity;
use attn_rt::bus::Logf;
use attn_rt::golang::text::to_lower;
use attn_rt::golang::{duration_string, quote};
use attn_rt::{CancelCtx, Hold, Lifetime, clock, golang, pausepoint};
use attn_store::NotificationRecord;
use parking_lot::Mutex;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use crate::prelude::*;
use attnd_base::daemon::facts::{NOTIFICATION_CREATED, NOTIFICATION_READ};
use attnd_base::pausepoints::LAUNCH_AWAITS_PLUGIN_HARNESS;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::login_env::{Answer, LoginEnv};
use attnd_state::daemon::steps::Step;

/// The time that `supervise` needs to call a connection stable. A plugin that exits before it connects restarts with a backoff
/// that reaches 61 s.
const PLUGIN_START_LIMIT: Duration = supervise::STABLE_CONNECTION;

const PLUGIN_START_LIMIT_TIMER: &str = "plugin-start-limit";

const LOGIN_ENV_FAILED: &str = "login_env_failed";

pub fn register(f: &mut Features) {
    f.step(Step::BeginLoginEnv, |d, _| async move {
        d.login_env.begin();
        Ok(())
    });
    f.step(Step::FollowLoginEnv, |d, _| async move {
        let discovered = d.clock.hold();
        let following = d.clone();
        d.life.go("followLoginEnv", async move {
            following.follow_login_env(discovered).await
        });
        Ok(())
    });
}

#[methods]
impl LoginEnv {
    pub fn new(life: Lifetime, log: Logf) -> Arc<LoginEnv> {
        Arc::new(LoginEnv {
            life,
            log,
            settled: Notify::new(),
            plugins_had_their_time: CancellationToken::new(),
            captures: Mutex::default(),
        })
    }

    /// Waits for the shell to answer, and runs it again when the last run failed.
    pub async fn wait(self: &Arc<Self>, ctx: &CancelCtx) -> Result<Vec<String>, String> {
        let capture = {
            let mut captures = self.captures.lock();
            let worked = captures.latest.clone().filter(|latest| {
                latest
                    .answer
                    .get()
                    .is_some_and(|answer| answer.err.is_none())
            });
            match captures.running.clone().or(worked) {
                Some(capture) => capture,
                None => self.start(&mut captures),
            }
        };
        Ok(capture.wait(ctx).await?.env.clone())
    }

    fn answered(&self) -> Option<Answer> {
        let captures = self.captures.lock();
        captures.latest.as_ref()?.answer.get().cloned()
    }
}

#[methods]
impl Daemon {
    /// The environment for something that is started now. The daemon's own when the shell cannot be read.
    pub async fn launch_env(&self, ctx: &CancelCtx) -> Result<Vec<String>, String> {
        let env = self.login_env.wait(ctx).await;
        env.map_err(|err| format!("stopped waiting for the login environment: {err}"))
    }

    pub fn capturing_login_env(&self) -> bool {
        self.login_env.answered().is_none()
    }

    pub fn login_env_failed(&self) -> bool {
        self.login_env
            .answered()
            .is_some_and(|answer| answer.err.is_some())
    }

    async fn follow_login_env(self: Arc<Self>, plugins_discovered: Hold) {
        let mut plugins_discovered = Some(plugins_discovered);
        let mut shown_failure = self.login_env_failure_still_unread().await;
        loop {
            let settled = self.login_env.settled.notified();
            if self.life.ctx().wait(settled).await.is_err() {
                return;
            }
            let latest = self.login_env.answered().unwrap_or_default();
            shown_failure = self.show_login_env_failure(&latest, shown_failure).await;
            self.ensure_available_agent_skills().await;
            self.project_harness_catalog().await;
            if let Some(discovered) = plugins_discovered.take() {
                let starting = self.clone();
                self.life
                    .go("startPluginsAfterLoginEnvCapture", async move {
                        starting
                            .start_plugins_after_login_env_capture(discovered)
                            .await
                    });
            }
        }
    }

    async fn login_env_failure_still_unread(&self) -> String {
        let existing = self
            .store
            .across_profiles("login-shell failure notifications are daemon-wide")
            .notifications("")
            .await
            .unwrap_or_else(|err| {
                self.logf(&format!(
                    "notifications: list before following the login environment: {err}"
                ));
                Vec::new()
            });
        let unread =
            |n: &NotificationRecord| n.kind == LOGIN_ENV_FAILED && n.read_at == golang::zero_time();
        existing
            .into_iter()
            .find(unread)
            .map(|n| n.cause)
            .unwrap_or_default()
    }

    /// Returns the failure that the user is shown now.
    async fn show_login_env_failure(self: &Arc<Self>, latest: &Answer, shown: String) -> String {
        let failure = match &latest.err {
            Some(err) => format!(
                "{} did not give attn its environment within the {} budget: {err}.",
                latest.shell,
                duration_string(SHELL_ENV_TIMEOUT)
            ),
            None => String::new(),
        };
        if failure == shown {
            return shown;
        }
        let existing = match self
            .store
            .across_profiles("login-shell failure notifications are daemon-wide")
            .notifications("")
            .await
        {
            Ok(existing) => existing,
            Err(err) => {
                self.logf(&format!(
                    "notifications: list before showing the login environment failure: {err}"
                ));
                return shown;
            }
        };
        for n in existing.iter().filter(|n| n.kind == LOGIN_ENV_FAILED) {
            match self
                .store
                .resolve_notification(&n.id, self.clock.wall(), NOTIFICATION_READ)
                .await
            {
                Ok(true) => self.announce_committed().await,
                Ok(false) => {}
                Err(err) => self.logf(&format!(
                    "notifications: resolve the login environment failure: {err}"
                )),
            }
        }
        if failure.is_empty() {
            return failure;
        }
        let impact = "Agents, shell panes and plugins started now do not get the variables and PATH from your shell's login files, and agents found only on that PATH read as still being checked. The next launch tries again, and this clears when a capture succeeds.";
        let notification = NotificationRecord {
            kind: LOGIN_ENV_FAILED.into(),
            severity: NotificationSeverity::Warning,
            title: "attn could not read your login shell's environment".into(),
            body: format!("{failure} {impact}"),
            trigger: "attn ran your login shell to read its environment.".into(),
            impact: impact.into(),
            cause: failure.clone(),
            source_kind: "login_shell".into(),
            source_id: latest.shell.clone(),
            ..NotificationRecord::default()
        };
        match self
            .store
            .add_notification(notification, self.clock.wall(), NOTIFICATION_CREATED)
            .await
        {
            Ok(_) => {
                self.announce_committed().await;
                failure
            }
            Err(err) => {
                self.logf(&format!(
                    "notifications: add the login environment failure: {err}"
                ));
                shown
            }
        }
    }

    /// Starts the plugins, and says that they had their time once the last could have connected.
    async fn start_plugins_after_login_env_capture(self: Arc<Self>, discovered: Hold) {
        let started = self.start_discovered_plugins().await;
        drop(discovered);
        if started > 0 {
            let mut limit = self
                .clock
                .new_timer(PLUGIN_START_LIMIT_TIMER, PLUGIN_START_LIMIT);
            if self.life.ctx().wait(limit.fired()).await.is_err() {
                return;
            }
        }
        self.login_env.plugins_had_their_time.cancel();
    }

    /// Waits until it is known whether this machine has the harness: until the login shell answered, and its plugin registered
    /// it or had its time.
    pub async fn await_harness(&self, ctx: &CancelCtx, agent: &str) {
        let agent = to_lower(agent.trim());
        if agent.is_empty() || agent == AGENT_SHELL {
            return;
        }
        self.latest_login_env().await;
        if let Some(checking) = self.harness_checking(&agent).await {
            if checking && self.login_env_failed() {
                let _ = self.launch_env(self.life.ctx()).await;
            }
            return;
        }
        loop {
            let next = self.next_plugin_change();
            tokio::pin!(next);
            if self.has_driver(&agent) || !self.await_plugin_registration(ctx, &agent, next).await {
                return;
            }
        }
    }

    async fn await_plugin_registration(
        &self,
        ctx: &CancelCtx,
        agent: &str,
        next: impl Future<Output = ()>,
    ) -> bool {
        let _elsewhere = clock::let_go(ctx);
        pausepoint::at(LAUNCH_AWAITS_PLUGIN_HARNESS).await;
        tokio::select! {
            () = next => true,
            () = self.login_env.plugins_had_their_time.cancelled() => {
                self.logf(&format!(
                    "harness {}: no plugin registered it within {} of the login environment capture",
                    quote(agent),
                    duration_string(PLUGIN_START_LIMIT)
                ));
                false
            }
            () = self.life.done().cancelled() => false,
        }
    }
}
