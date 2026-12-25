use attn_foundation::command::HandlerError;
use attn_store::AutomationRun;

use crate::daemon::Daemon;

fn failure_comment(run: &AutomationRun, message: &str) -> String {
    format!(
        "Automation delivery failed: {message} (automation run {})",
        run.id
    )
}

impl Daemon {
    /// Ends a run that waits. One that has launched its agent goes on. The caller holds the automations.
    pub(super) async fn cancel_automation_run(
        &self,
        run: &AutomationRun,
        reason: &str,
        message: &str,
    ) -> Result<(), HandlerError> {
        if run.launched_at.is_some() {
            return Ok(());
        }
        let now = self.clock.wall();
        let mut failures = Vec::new();
        if !run.seed_id.trim().is_empty() {
            let comment = failure_comment(run, message);
            let recorded = self.record_automation_outcome(run, &comment).await;
            failures.extend(recorded.err());
        }
        let cancelled = self
            .store
            .mark_automation_run_cancelled(&run.id, reason, now);
        if let Err(err) = cancelled.await {
            failures.push(super::failed("mark run cancelled", err.into()));
        }
        self.broadcast_automations_changed(&[run.definition_id])
            .await;
        super::joined(failures)
    }
}
