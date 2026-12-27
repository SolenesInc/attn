use attn_harness::harness::SkillDirs;
use attn_transcript::attnskill::SkillsDirs;

use super::runtime::variables;
use crate::daemon::Daemon;

impl Daemon {
    /// Where the harnesses read skills, below a home folder.
    pub async fn workflow_skills_dirs(
        &self,
        harnesses: Vec<String>,
    ) -> impl FnOnce(&str) -> SkillsDirs + Send + use<> {
        let env = variables(&self.plugin_command_env(&[]).await);
        let known = self.harnesses().all();
        let of = |id: String| known.iter().find(|harness| harness.id == id);
        let named: Vec<SkillDirs> = harnesses
            .into_iter()
            .filter_map(|id| of(id)?.skill_dirs.clone())
            .collect();
        move |home_dir: &str| {
            let lookup = |name: &str| env.get(name).cloned().unwrap_or_default();
            let (mut dirs, mut refusals) = (Vec::new(), Vec::new());
            for skill_dirs in named {
                match skill_dirs(&lookup, home_dir) {
                    Ok(resolved) => dirs.extend(resolved),
                    Err(err) => refusals.push(err.to_string()),
                }
            }
            let done = match refusals.is_empty() {
                true => Ok(()),
                false => Err(refusals.join("\n")),
            };
            (dirs, done)
        }
    }
}
