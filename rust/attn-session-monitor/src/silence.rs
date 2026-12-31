use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use attn_protocol::SessionState;
use attn_rt::golang::duration_string;

use crate::registry::Monitor;
use crate::state::{Cause, Change, Origin};
use crate::trace::STATE_SOURCE_PLUGIN_DRIVER;

const PLUGIN_DRIVER_SILENCE_GRACE: Duration = Duration::from_mins(2);
pub const PLUGIN_DRIVER_SILENCE_TIMER: &str = "plugin-driver-silence";

const PLUGIN_DRIVER_DECLARED_STATES: [SessionState; 4] = [
    SessionState::Working,
    SessionState::Idle,
    SessionState::WaitingInput,
    SessionState::PendingApproval,
];

impl Monitor {
    pub fn arm_driver_silence(self: &Arc<Self>, run: &str, plugin: &str) {
        let mut locked = self.lock();
        if self.registry.closed.load(Ordering::SeqCst) {
            return;
        }
        let host = &self.registry.host;
        let (monitor, run, plugin) = (self.clone(), run.to_string(), plugin.to_string());
        locked.silence = Some(host.life().after_func(
            host.clock(),
            PLUGIN_DRIVER_SILENCE_TIMER,
            PLUGIN_DRIVER_SILENCE_GRACE,
            move || Box::pin(async move { monitor.declare_driver_silent(&run, &plugin).await }),
        ));
    }

    async fn declare_driver_silent(self: &Arc<Self>, run: &str, plugin: &str) {
        let (state, label) = {
            let locked = self.lock();
            let state = locked.state.state.clone();
            let declared = PLUGIN_DRIVER_DECLARED_STATES.contains(&state);
            if locked.run_record.id != run || !declared {
                return;
            }
            (state, locked.label.clone())
        };
        self.log(format!(
            "plugin driver silent: session={label} plugin={plugin} run={run} state={state} no report for {}; declaring unknown",
            duration_string(PLUGIN_DRIVER_SILENCE_GRACE)
        ));
        let mut change = Change::new(SessionState::Unknown, Cause::PluginDriverSilent);
        change.origin = Origin {
            source: STATE_SOURCE_PLUGIN_DRIVER.into(),
            detail: "driver silent".into(),
            observed_at: None,
        };
        self.apply_state(change).await;
    }

    pub fn note_driver_report(self: &Arc<Self>) -> bool {
        self.lock().silence.take().is_some()
    }
}
