//! Keeps the skills that attn gives to agents in the folders where each harness reads them.

use attn_foundation::{config, setting};
use attn_harness::harness::{Harness, Installation};
use attn_rt::files;
use attn_transcript::attnskill;

use super::attn_stack::Installs;
use crate::daemon::Daemon;

impl Daemon {
    pub async fn ensure_available_agent_skills(&self) {
        match files::outside(attnskill::replace_retired_attn_skill_with_pointer).await {
            Err(err) => self.logf(&format!(
                "failed to replace the retired attn skill with its pointer: {err}"
            )),
            Ok(None) => self.logf(&format!(
                "skipping the retired attn skill's pointer for instance {}",
                attn_rt::golang::quote(&config::instance_label())
            )),
            Ok(Some(kept)) => {
                for dir in kept {
                    self.logf(&format!(
                        "kept the skill at {dir}: it holds files attn did not install"
                    ));
                }
            }
        }
        if self.enrollment_status().is_outpost() {
            self.follow_attn_stack_setting().await;
        }
        self.ensure_enabled_workflow_skills().await;
        self.ensure_plugin_skills().await;
    }

    async fn ensure_plugin_skills(&self) {
        let data_root = self.data_root.to_string_lossy().into_owned();
        if data_root.trim().is_empty() {
            return;
        }
        let harnesses = self.available_skill_harnesses().await;
        let dirs = self.workflow_skills_dirs(harnesses).await;
        let desired = self.enabled_plugin_skills();
        let sync =
            move |fs: &files::Fs| attnskill::sync_plugin_skills(fs, &data_root, dirs, &desired);
        match files::outside(sync).await {
            Err(err) => self.logf(&format!("failed to sync plugin skills: {err}")),
            Ok(false) => self.logf(&format!(
                "skipping user-global plugin skill sync for instance {}",
                attn_rt::golang::quote(&config::instance_label())
            )),
            Ok(true) => {}
        }
    }

    async fn available_skill_harnesses(&self) -> Vec<String> {
        self.latest_login_env().await;
        let mut harnesses = Vec::new();
        for harness in self.harnesses().all() {
            if harness.skill_dirs.is_some() && self.installed_and_offered(&harness).await {
                harnesses.push(harness.id);
            }
        }
        harnesses.sort();
        harnesses
    }

    async fn installed_and_offered(&self, harness: &Harness) -> bool {
        for (_, adapter) in harness.adapters() {
            let health = adapter.health(self.life.ctx()).await;
            if health.offered && health.installation != Installation::Missing {
                return true;
            }
        }
        false
    }

    /// The harnesses that can start with a task of their own, unless they are known to be missing.
    pub async fn available_delegation_harnesses(&self) -> Vec<String> {
        let mut available = Vec::new();
        for harness in self.harnesses().all() {
            let (mut takes_task, mut present) = (false, false);
            for (_, adapter) in harness.adapters() {
                let health = adapter.health(self.life.ctx()).await;
                takes_task |= health.offered && adapter.facts().options.initial_prompt;
                present |= health.installation != Installation::Missing;
            }
            if takes_task && present {
                available.push(harness.id);
            }
        }
        available.sort();
        available
    }

    pub async fn ensure_enabled_workflow_skills(&self) {
        let enabled = self.store.delegation_preferences().await;
        if !enabled.is_ok_and(|preferences| preferences.workflow_skill_enabled) {
            return;
        }
        let harnesses = self.available_delegation_harnesses().await;
        let stack = self.on(&setting::ATTN_STACK_ENABLED);
        let installs = Installs::Workflow { stack };
        let (synced, done) = self.sync_workflow_skills(harnesses, installs).await;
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
