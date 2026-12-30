use std::sync::Arc;

use attn_asks::automation::Snapshot;
use attn_rt::{CancelCtx, pausepoint};
use attn_store::{AUTOMATION_RUN_STATE_PENDING, AutomationOccurrence, AutomationRun};

use crate::prelude::*;
use attnd_base::pausepoints::AUTOMATION_RECOVERY_AWAITS_GIT_HUB;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;

pub fn register(f: &mut Features) {
    f.step(Step::RecoverAutomations, |d, home| async move {
        match home.err() {
            None => d.recover_automations_at_start(&home).await,
            Some(_) => Ok(()),
        }
    });
}

/// GitHub is asked again for a review that never started, so its run waits for that answer.
fn recovers(run: &AutomationRun, occurrence: Option<&AutomationOccurrence>) -> bool {
    run.launched_at.is_some() || occurrence.is_none_or(|occurrence| occurrence.provider != "github")
}

#[methods]
impl Daemon {
    /// Delivers the runs that were claimed and never got to their end.
    pub async fn recover_automations(self: &Arc<Self>, home: &CancelCtx) {
        if home.err().is_some() {
            return;
        }
        for claimed in self.pending_runs().await {
            if home.err().is_some() {
                return;
            }
            let Some(occurrence) = self.occurrence_to_recover(&claimed).await else {
                continue;
            };
            let _automations = self.crew.automations.lock().await;
            let recovered = async {
                let run = self
                    .store
                    .for_profile(&claimed.profile_id)
                    .automation_run(&claimed.id)
                    .await?;
                let run = run.ok_or("automation run missing")?;
                if run.state != AUTOMATION_RUN_STATE_PENDING || !recovers(&run, occurrence.as_ref())
                {
                    return Ok(());
                }
                match self.deliver_automation_run(home, &run).await {
                    Err(err) if home.err().is_none() => {
                        Err(self.automation_delivery_failed(&run, err).await)
                    }
                    delivered => delivered,
                }
            };
            if let Err(err) = recovered.await {
                self.logf(&format!("automation recovery run {}: {err}", claimed.id));
            }
        }
    }

    async fn pending_runs(&self) -> Vec<AutomationRun> {
        self.store
            .pending_automation_runs()
            .await
            .unwrap_or_else(|err| {
                self.logf(&format!("automation recovery list: {err}"));
                Vec::new()
            })
    }

    /// None when it cannot be read.
    async fn occurrence_to_recover(
        &self,
        run: &AutomationRun,
    ) -> Option<Option<AutomationOccurrence>> {
        let id = &run.occurrence_id;
        let read = self.store.automation_occurrence(id).await;
        read.map_err(|err| self.logf(&format!("automation recovery occurrence {id}: {err}")))
            .ok()
    }

    async fn recover_automations_at_start(
        self: &Arc<Self>,
        home: &CancelCtx,
    ) -> Result<(), String> {
        let stopping = || match self.life.ended() {
            true => Err("the daemon is stopping".into()),
            false => Ok(()),
        };
        if self.pending_run_needs_github().await {
            pausepoint::at(AUTOMATION_RECOVERY_AWAITS_GIT_HUB).await;
            if home.wait(self.github_hosts_looked_for()).await.is_err() {
                return stopping();
            }
        }
        stopping()?;
        self.recover_automations(home).await;
        Ok(())
    }

    async fn pending_run_needs_github(&self) -> bool {
        for run in self.pending_runs().await {
            let Some(occurrence) = self.occurrence_to_recover(&run).await else {
                continue;
            };
            let Ok(snapshot) = serde_json::from_str::<Snapshot>(&run.snapshot_json) else {
                continue;
            };
            if recovers(&run, occurrence.as_ref())
                && snapshot.location.kind == "repository_worktree"
            {
                return true;
            }
        }
        false
    }
}
