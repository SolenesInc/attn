use std::collections::HashSet;
use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_foundation::who::Actor;
use attn_protocol::{DelegateMessage, DelegationOperation, SessionID};
use attn_rt::CancelCtx;

impl Daemon {
    /// Starts an agent on work of its own. This daemon starts none yet.
    pub async fn start_delegation(
        self: &Arc<Self>,
        _: &CancelCtx,
        _: &DelegateMessage,
        _: Option<Actor>,
    ) -> Result<DelegationOperation, HandlerError> {
        Err("this daemon starts no delegation yet".into())
    }

    /// Whether the caller sent the target's agent, or one above it.
    pub async fn in_delegation_chain(&self, caller: &str, profile: &str, target: &str) -> bool {
        let dispatches = self.dispatches().await;
        let mut seen: HashSet<SessionID> = HashSet::new();
        let mut at = SessionID::from(target);
        while seen.insert(at.clone()) {
            let Some(above) = dispatches.dispatchers.get(&at) else {
                return false;
            };
            let Some(dispatcher) = self.session_of_actor(above).await else {
                return false;
            };
            let ancestor = self.store.session(&dispatcher).await;
            if ancestor.is_none_or(|ancestor| ancestor.profile_id != profile) {
                return false;
            }
            if dispatcher == *caller {
                return true;
            }
            at = dispatcher;
        }
        false
    }
}

use attn_foundation::config;
use attn_harness::Error;
use attn_protocol::{Harness, SessionDelegationRole};
use attn_rt::files;
use attn_rt::golang::quote;
use attn_transcript::attnskill;

use crate::daemon::Daemon;

/// The roles of delegated sessions.
impl Daemon {
    pub async fn session_delegation_role(&self, session: &str) -> Option<SessionDelegationRole> {
        let mut roles = self
            .store
            .session_delegation_roles()
            .await
            .unwrap_or_default();
        roles.remove(session)
    }
}

impl Daemon {
    /// Puts attn's workflow skill where the harness of a delegated agent reads it.
    pub async fn ensure_delegation_workflow_skill(
        &self,
        harness: &str,
        required: bool,
        attn_stack: bool,
    ) -> Result<(), Error> {
        let skills = self.workflow_skills_dirs(vec![harness.into()]).await;
        let (synced, done) = files::run(move |fs| {
            attnskill::ensure_workflow_skills_installed(fs, skills, attn_stack)
        })
        .await;
        for left in &synced.uncleaned {
            self.logf(&format!(
                "could not remove the Attn Stack's skills from {}: {}",
                left.dir, left.err
            ));
        }
        done.map_err(|err| format!("sync attn-workflow before delegated role launch: {err}"))?;
        if !synced.attempted {
            self.logf(&format!(
                "skipping user-global attn-workflow skill sync for instance {}",
                quote(&config::instance_label())
            ));
            return Ok(());
        }
        if synced.installed.is_empty() && required {
            let harness = quote(harness);
            return Err(format!(
                "harness {harness} has no supported attn-workflow skill directory"
            )
            .into());
        }
        Ok(())
    }
}

impl Daemon {
    /// The harnesses that take a delegated task, by their ids.
    pub async fn delegation_harnesses(&self) -> Vec<Harness> {
        let mut listed = Vec::new();
        for harness in self.harnesses().all() {
            let mut takes = false;
            for (_, adapter) in harness.adapters() {
                takes = takes
                    || adapter.facts().options.initial_prompt
                        && adapter.health(self.life.ctx()).await.offered;
            }
            if takes {
                listed.push(crate::plugins::harness_record(self.life.ctx(), &harness).await);
            }
        }
        listed.sort_by(|a, b| a.id.cmp(&b.id));
        listed
    }
}
