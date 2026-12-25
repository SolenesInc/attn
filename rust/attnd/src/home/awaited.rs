use std::path::Path;
use std::time::SystemTime;

use attn_foundation::setting::{self, Stage};
use attn_harness::Error;
use attn_machine::analytics::Stream;
use attn_rt::bus::Logf;
use attn_rt::files::Fs;
use serde::Serialize;

use crate::daemon::Daemon;

impl Daemon {
    /// Looks for a newer release again and again. Nothing looks for one yet.
    pub async fn run_release_check_loop(&self) {}
}

/// Ends or undoes a move of the home that the daemon stopped in the middle of, before anything opens the store. No move
/// starts here yet, so none is cut.
pub fn settle_home_move_at_start(_: &Fs, _: &Path, _: &str, _: &Logf) -> Result<(), String> {
    Ok(())
}

/// What an agent was started with to say what gets in its way.
#[derive(Clone, Debug, Default)]
pub struct VentLaunch {
    pub vent: bool,
    pub tool_vents: bool,
    pub experimental: Vec<String>,
}

impl Daemon {
    pub fn analytics_enabled(&self) -> bool {
        if !self.on(&setting::ANALYTICS_ENABLED) {
            return false;
        }
        let shared = || !self.setting(&setting::ANALYTICS_SUBJECT_SECRET).is_empty();
        self.role.idle_reason().is_none() || !self.enrollment_status().is_home() && shared()
    }

    pub async fn launch_vent_intent(&self, session: &str) -> VentLaunch {
        if let Some(intent) = self.store.launch_intent(session).await {
            return VentLaunch {
                vent: intent.vent,
                tool_vents: intent.tool_vents,
                experimental: intent.experimental,
            };
        }
        let vent = self.analytics_enabled();
        let experimental = setting::all()
            .filter(|setting| setting.info.stage == Stage::Experimental && self.on(setting));
        VentLaunch {
            vent,
            tool_vents: vent && self.on(&setting::ANALYTICS_TOOL_VENTS),
            experimental: experimental
                .map(|setting| setting.key.to_string())
                .collect(),
        }
    }
}

/// Analytics, which nothing writes yet.
impl Daemon {
    pub async fn analytics_captured_since(&self, _: SystemTime) -> bool {
        false
    }

    pub async fn append_analytics_at(
        &self,
        _: Stream,
        _: &str,
        _: &str,
        _: SystemTime,
        _: &(impl Serialize + Sync),
    ) -> Result<(), Error> {
        Ok(())
    }
}

impl Daemon {
    /// Keeps what a finished run did, for the analytics. None are kept yet.
    pub async fn record_run_ended(
        &self,
        _: &std::sync::Arc<attn_session_monitor::Monitor>,
        _: attn_session_monitor::Run,
    ) {
    }
}
