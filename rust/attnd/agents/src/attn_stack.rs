//! The skills of the Attn Stack, which the user turns on beside the attn-workflow skill.

use std::sync::Arc;

use attn_foundation::command::{Caller, HandlerError, Then, WorkflowInstallArgs};
use attn_foundation::{config, setting};
use attn_rt::CancelCtx;
use attn_rt::golang::quote;
use attn_transcript::attnskill::Uncleaned;

use crate::prelude::*;
use attnd_base::agents::attn_stack::Installs;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const NEEDS_WORKFLOW_SKILL: &str = "the Attn Stack needs the attn-workflow skill: install it with attn workflow install, or with Install attn-workflow in Settings → Skills";

pub fn register(f: &mut Features) {
    f.catalog_legacy("workflow install", Daemon::run_workflow_install);
}

fn left_behind(uncleaned: &[Uncleaned]) -> Option<String> {
    let folders = uncleaned.iter();
    let folders: Vec<String> = folders
        .map(|left| format!("{} ({})", left.dir, left.err))
        .collect();
    (!folders.is_empty()).then(|| format!(
        "The Attn Stack is off, but attn could not remove its skills from {}. Once attn can reach the folder, turn the Attn Stack off again to remove them: attn settings set attn_stack_enabled false.",
        folders.join(", ")
    ))
}

#[methods]
impl Daemon {
    async fn run_workflow_install(
        self: Arc<Self>,
        _: CancelCtx,
        _: Caller,
        args: WorkflowInstallArgs,
    ) -> Result<Then, HandlerError> {
        self.install_workflow_skill(&args.message, args.render)
            .await
    }

    fn harness_ids(&self) -> Vec<String> {
        let all = self.harnesses().all().into_iter();
        all.map(|harness| harness.id).collect()
    }

    /// Installs or removes the skills. Gives what the user should know about folders that attn could not clean.
    pub async fn sync_attn_stack(&self, on: bool) -> Result<Option<String>, String> {
        let mut harnesses = self.harness_ids();
        if on {
            let preferences = self.store.delegation_preferences().await;
            if !preferences
                .map_err(|err| err.to_string())?
                .workflow_skill_enabled
            {
                return Err(NEEDS_WORKFLOW_SKILL.into());
            }
            harnesses = self.available_delegation_harnesses().await;
        }
        let dirs = self.workflow_skills_dirs(harnesses).await;
        let installs = Installs::Stack { on };
        let (synced, done) = self.sync_workflow_skills(dirs, installs).await;
        done.map_err(|err| format!("install the Attn Stack: {err}"))?;
        if !on {
            return Ok(left_behind(&synced.uncleaned));
        }
        if !synced.attempted {
            let instance = quote(&config::instance_label());
            return Err(format!(
                "installing the Attn Stack is disabled for instance {instance}"
            ));
        }
        if synced.installed.is_empty() {
            return Err(
                "no available harness has a supported skills directory for the Attn Stack".into(),
            );
        }
        Ok(None)
    }

    /// As `sync_attn_stack` on an outpost, whose setting the home changes.
    pub async fn follow_attn_stack_setting(&self) {
        let (harnesses, installs) = match self.on(&setting::ATTN_STACK_ENABLED) {
            true => (
                self.available_delegation_harnesses().await,
                Installs::Workflow { stack: true },
            ),
            false => (self.harness_ids(), Installs::Stack { on: false }),
        };
        let dirs = self.workflow_skills_dirs(harnesses).await;
        if let (_, Err(err)) = self.sync_workflow_skills(dirs, installs).await {
            self.logf(&format!("follow the Attn Stack setting: {err}"));
        }
    }
}
