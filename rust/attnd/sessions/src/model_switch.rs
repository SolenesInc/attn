//! Records the model that a terminal's agent goes on with after a switch made inside it.

use std::sync::Arc;

use attn_foundation::launchmodel::LaunchModel;
use attn_harness::Error;
use attn_harness::harness::{Adapter, Kind};
use attn_protocol::{HarnessModel, HookModelSwitchedMessage};
use attn_rt::bus::Event;
use attn_rt::receive::{Recovery, SocketCaller, within_profile};
use serde_json::{Value, json};

use crate::prelude::*;
use attnd_base::daemon::facts::SESSION_LAUNCH_CHANGED;
use attnd_base::sessions::launch_model::LaunchTarget;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.commands.socket(
        Daemon::hook_model_switched,
        within_profile(|d: &Daemon, profile, m: &HookModelSwitchedMessage| {
            Box::pin(d.require_terminal_in_profile(profile, &m.id))
        }),
        Recovery::Served,
    );
}

/// The listed model that the harness now runs. A harness can leave a variant out of what it reports, and the name that the
/// user gave can still carry it.
fn listed_model<'a>(
    adapter: &dyn Adapter,
    listed: &'a [HarnessModel],
    reported: &'a str,
    requested: &str,
) -> &'a str {
    let runs = |id: &str| adapter.runs_model(reported, id);
    let mut ids = listed.iter().map(|model| &*model.id);
    ids.clone()
        .find(|id| *id == requested && runs(id))
        .or_else(|| ids.clone().find(|id| *id == reported))
        .or_else(|| ids.find(|id| runs(id)))
        .unwrap_or(reported)
}

#[methods]
impl Daemon {
    async fn hook_model_switched(
        self: Arc<Self>,
        _: SocketCaller,
        m: HookModelSwitchedMessage,
    ) -> Value {
        match self.record_model_switch(m).await {
            Ok(()) => json!({"ok": true}),
            Err(err) => json!({"ok": false, "error": err.to_string()}),
        }
    }

    async fn record_model_switch(
        self: &Arc<Self>,
        m: HookModelSwitchedMessage,
    ) -> Result<(), Error> {
        let reported = m.to_model.trim();
        if reported.is_empty() {
            return Err("missing model".into());
        }
        let id = self.session_in_terminal(&m.id).await;
        let Some(session) = self.store.session(&id).await else {
            return Ok(());
        };
        let adapter = self.adapter(&session.agent, Kind::Terminal)?;
        let target = LaunchTarget {
            host: session.host.unwrap_or_default(),
            profile: session.profile_id,
            harness: session.agent,
            kind: Kind::Terminal,
        };
        let listed = self.launch_catalog(self.life.ctx(), &target, false).await?;
        let listed = listed.unwrap_or_default();
        let requested = m.requested_model.as_deref().unwrap_or_default().trim();
        let model = listed_model(&*adapter, &listed, reported, requested);
        let facts = vec![Event::new(SESSION_LAUNCH_CHANGED, &id)];
        let model = LaunchModel::recorded(model);
        if self.store.set_terminal_model(&id, model, facts).await? {
            self.announce_committed().await;
        }
        Ok(())
    }
}
