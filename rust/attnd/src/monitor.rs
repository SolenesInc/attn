//! The session monitor's place in the daemon: what each session does, who is asked about it, and what that costs.

#![allow(dead_code)]

pub(crate) mod activity;
mod activity_settings;
mod attention;
pub mod awaited;
mod brout;
mod calls;
mod catch_up;
mod conversation;
mod headless;
mod home;
mod host;
mod index;
mod leaves;
pub(crate) mod model_calls;
mod policy;
pub(crate) mod presence;
mod reactions;
mod saver;
mod starts;
pub(crate) mod title;
mod trace;
mod unconverted;

pub(crate) use headless::HeadlessCall;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::SystemTime;

use attn_rt::{gojson, golang};
use attn_session_monitor::View;
use parking_lot::Mutex;
use serde::Serializer;

use crate::daemon::{Daemon, Features, Step};

const SHELL: &str = "shell";

#[derive(Default)]
pub struct Monitors {
    index: Arc<index::Index>,
    terminals_dirty: AtomicBool,
    attention: attention::Ledger,
    activity: activity::ActivityRuns,
    running: model_calls::Running,
    spare: model_calls::SpareSlot,
    departed_present_until: Mutex<Option<SystemTime>>,
}

fn parse_time(text: &str) -> Result<Option<SystemTime>, String> {
    if text.is_empty() {
        return Ok(None);
    }
    let parsed = golang::parse_rfc3339(text);
    parsed
        .map(|at| Some(at).filter(|at| *at != golang::zero_time()))
        .ok_or_else(|| format!("{} is no time", golang::quote(text)))
}

fn write_usd<S: Serializer>(usd: &Option<f64>, to: S) -> Result<S::Ok, S::Error> {
    gojson::write_float(&usd.unwrap_or_default(), to)
}

impl Monitors {
    pub fn each(&self) -> Vec<Arc<attn_session_monitor::Monitor>> {
        let monitors = self.index.each().into_iter();
        monitors.map(|(_, monitor)| monitor).collect()
    }

    fn copied(&self, session: &str) -> bool {
        self.index.copied(session)
    }
}

impl Daemon {
    /// Whether a reload replaced the run in the session.
    pub fn run_replaced(&self, session: &str, run: &str) -> bool {
        self.monitors.index.run_replaced(session, run)
    }

    /// The conversation that the activity line was written from is another now.
    pub fn reset_session_activity(&self, session: &str) {
        self.monitors.activity.forget(session);
    }

    pub(crate) async fn session_runtime_view(&self, session: &str) -> Option<View> {
        match self.committed_session_view(session) {
            Some(view) => Some(view),
            None => self.stored_monitor_view(session).await,
        }
    }

    pub(crate) async fn runtime_view(self: &Arc<Self>, session: &str) -> View {
        self.session_runtime_view(session).await.unwrap_or_default()
    }

    pub(crate) async fn classifier_harness(&self, agent: &str) -> String {
        match self.answers_one_shot(agent) {
            true => agent.into(),
            false => "claude".into(),
        }
    }
}

pub fn register(f: &mut Features) {
    f.step(Step::StartSessionMonitors, |d, _| async move {
        for session in d.store.sessions("").await {
            d.start_session_monitor(&session.id).await;
        }
        Ok(())
    });
    f.step(Step::ResolveDueMonitors, |d, _| async move {
        d.monitor_registry().resolve_due(d.clock.wall()).await;
        Ok(())
    });
    f.step(Step::RunSessionResolver, |d, _| async move {
        let monitors = d.monitor_registry().clone();
        d.life
            .go("runSessionResolver", async move { monitors.run().await });
        Ok(())
    });
    f.left_out(&unconverted::UNCONVERTED);
}
