//! What other features do and this feature needs, until they are here to be called.

use std::time::SystemTime;

use attn_foundation::command::HandlerError;
use attn_foundation::setting::Setting;
use attn_foundation::who::Address;
use attn_garden::garden::Seed;
use attn_machine::jobs::Runner;
use attn_protocol::{PR, PullRequestLinkMessage, PullRequestLinkResult};
use attn_rt::CancelCtx;
use attn_rt::docstore::Collection;

use crate::daemon::Daemon;

impl Daemon {
    /// The life of this daemon as home. This daemon runs only as home.
    pub fn home_context(&self) -> Result<CancelCtx, String> {
        Ok(self.life.ctx().clone())
    }

    pub fn setting(&self, setting: &Setting) -> String {
        let set = self.store.setting(&setting.key);
        setting.with_default(&set).to_string()
    }

    pub fn add_warning(&self, code: &str, message: &str) {
        self.logf(&format!("warning {code}: {message}"));
    }

    /// Harvests the seeds whose conditions came true.
    pub async fn settle_harvest_conditions(&self) {}

    /// Err(None) when no garden is declared.
    pub async fn seeds_collection(&self) -> Result<Collection, Option<String>> {
        Err(None)
    }

    pub async fn read_seed(&self, seed: &str) -> Result<Seed, HandlerError> {
        Err(format!("no seed {seed} is planted here").into())
    }

    /// The part of the command that the session's monitor does, on the machine of the session.
    pub async fn link_pull_request(
        &self,
        _: PullRequestLinkMessage,
    ) -> Result<PullRequestLinkResult, HandlerError> {
        Err("session monitors do not link pull requests yet".into())
    }

    /// The mailboxes that a session reads: its own, and the one of the crew member it is.
    pub async fn inbox_role_addresses(&self, session: &str) -> Vec<Address> {
        vec![Address::session(session)]
    }

    pub async fn inbox_address_of(&self, session: &str) -> Address {
        Address::session(session)
    }

    /// The session that reads the mailbox now.
    pub async fn inbox_holder(&self, of: &Address) -> Option<String> {
        of.as_session().map(str::to_string)
    }

    pub fn kick_inbox(&self, _: &Address) {}

    pub async fn publish_wait_view_changed(&self, of: &Address) {
        if let Some(seed) = of.as_tender_of() {
            self.publish_fact("seed.wait_view.changed", seed).await;
        }
    }

    pub fn job_queue(&self) -> Option<Runner> {
        None
    }

    /// Starts the automations that wait for a review request.
    pub async fn observe_github_review_requests(&self, _: &str, _: &[PR], _: SystemTime) {}
}
