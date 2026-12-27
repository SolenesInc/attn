use attn_foundation::{config, setting};
use attn_transcript::attnskill::SkillsDirs;

use crate::prelude::*;
use attnd_base::agents::attn_stack::Installs;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// The same, in the folders that `dirs` names for a home folder.
    pub async fn ensure_enabled_workflow_skills_in(
        &self,
        dirs: impl FnOnce(&str) -> SkillsDirs + Send + 'static,
    ) {
        let enabled = self.store.delegation_preferences().await;
        if !enabled.is_ok_and(|preferences| preferences.workflow_skill_enabled) {
            return;
        }
        let stack = self.on(&setting::ATTN_STACK_ENABLED);
        let installs = Installs::Workflow { stack };
        let (synced, done) = self.sync_workflow_skills(dirs, installs).await;
        match done {
            Err(err) => self.logf(&format!("failed to ensure attn-workflow skill: {err}")),
            Ok(()) if !synced.attempted => self.logf(&format!(
                "skipping user-global attn-workflow skill sync for instance {}",
                attn_rt::golang::quote(&config::instance_label())
            )),
            Ok(()) => {}
        }
    }
}
