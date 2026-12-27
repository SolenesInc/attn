use attn_rt::files;
use attn_rt::files::Outside;
use attn_transcript::attnskill;
use attn_transcript::attnskill::{SkillsDirs, Sync};

use crate::prelude::*;
use attnd_base::agents::attn_stack::Installs;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    pub async fn sync_workflow_skills(
        &self,
        dirs: impl FnOnce(&str) -> SkillsDirs + Send + 'static,
        installs: Installs,
    ) -> (Sync, Result<(), String>) {
        let sync = move |fs: &Outside| match installs {
            Installs::Workflow { stack } => {
                attnskill::ensure_workflow_skills_installed(fs, dirs, stack)
            }
            Installs::Stack { on } => attnskill::sync_attn_stack(fs, dirs, on),
        };
        let (synced, done) = files::outside(sync).await;
        for left in &synced.uncleaned {
            self.logf(&format!(
                "could not remove the Attn Stack's skills from {}: {}",
                left.dir, left.err
            ));
        }
        (synced, done)
    }
}
