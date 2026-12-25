//! What other features do and this feature needs, until they are here to be called.

use std::time::SystemTime;

use attn_foundation::command::HandlerError;
use attn_foundation::setting::Setting;
use attn_foundation::who::Address;
use attn_garden::garden::Seed;
use attn_machine::jobs::Runner;
use attn_machine::machinevitals::{Sampler, Vitals};
use attn_protocol::{
    CheckoutInspectMessage, CheckoutInspection, CreateWorktreeFromBranchMessage,
    CreateWorktreeMessage, DeleteWorktreeMessage, DeleteWorktreeResultMessage, GetRepoInfoMessage,
    GetRepoInfoResultMessage, PR, PullRequestLinkMessage, PullRequestLinkResult, Session,
    WorktreeCreation,
};
use attn_rt::CancelCtx;
use attn_rt::docstore::Collection;
use attn_rt::golang::quote;
use attn_store::{PluginSetup, SavedCheckout, SetupPlugins, Worktree};
use serde::Serialize;

use super::worktree_saved::{Removal, kept};
use crate::daemon::Daemon;

pub const BEFORE_CREATE: &str = "worktree.before_create";
pub const CREATE_PROVIDER: &str = "worktree.create";
pub const AFTER_CREATE: &str = "worktree.after_create";

/// What a plugin hears before a worktree is made, and what one that makes it is asked for.
#[derive(Debug, Clone, Default, Serialize)]
pub struct BeforeCreate {
    pub main_repo: String,
    pub branch: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub starting_from: String,
    pub requested_path: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct AfterCreate {
    pub main_repo: String,
    pub path: String,
    pub branch: String,
}

/// A worktree that a plugin made.
pub struct ProvidedWorktree {
    pub path: String,
    pub branch: String,
    pub plugin: String,
}

pub fn plugin_not_connected(plugin: &str, surface: &str) -> attn_git::Error {
    let plugin = quote(plugin);
    attn_git::Error::new(format!(
        "plugin {plugin} is not connected, so its {surface} did not run"
    ))
}

/// The plugins that set a worktree up: those that its record names, or all that could have when it names none.
#[derive(Debug, Clone, Default)]
pub struct SetupBy {
    pub known: bool,
    pub plugins: Vec<String>,
}

impl SetupBy {
    pub fn stored(&self) -> SetupPlugins {
        self.known.then(|| self.plugins.clone())
    }
}

fn not_asked(host: Option<&str>) -> attn_git::Error {
    let host = host.unwrap_or_default();
    attn_git::Error::new(format!("machine {host} cannot be asked yet"))
}

impl Daemon {
    /// The life of this daemon as home. This daemon runs only as home.
    pub fn home_context(&self) -> Result<CancelCtx, String> {
        Ok(self.life.ctx().clone())
    }

    pub fn setting(&self, setting: &Setting) -> String {
        let set = self.store.setting(&setting.key);
        setting.with_default(&set).to_string()
    }

    /// Whether the id is the one of this machine. An empty one is.
    pub fn is_here(&self, host: &str) -> bool {
        host.is_empty() || host == self.store.machine_id()
    }

    /// Go's runsHere: neither on an outpost nor copied from one.
    pub async fn runs_here(&self, session: &Session) -> bool {
        if session.host.is_some() {
            return false;
        }
        let place = self.store.session_host(&session.id).await;
        let copied = place.is_some_and(|(_, copied)| copied);
        !copied
            && self
                .store
                .session_runtime_records(&session.id)
                .await
                .home_id
                .is_empty()
    }

    /// The folder of a session of this machine, or "".
    pub async fn local_directory(&self, session: &Session) -> String {
        let place = self.store.session_host(&session.id).await;
        let here = place.is_some_and(|(host, copied)| copied || self.is_here(&host));
        match here && !session.id.is_empty() {
            true => session.directory.trim().into(),
            false => String::new(),
        }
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

    /// The seeds of all profiles, as the garden remembers them. What reads them decides on removals, so it must not hear
    /// that there are none.
    pub async fn remembered_garden_seeds(&self) -> Result<Vec<Seed>, String> {
        Err("no garden is declared".into())
    }

    pub async fn dispatches_collection(&self) -> Result<Collection, String> {
        Err("no garden is declared".into())
    }

    /// Records where the sessions in the folder worked, before it goes.
    pub async fn capture_garden_executions_in_directory(&self, _target: &str, _path: &str) {}

    /// Whether an open seed can continue from the branch.
    pub async fn garden_keeps_branch(&self, _target: &str, _repo: &str, _branch: &str) -> bool {
        true
    }

    pub async fn append_attn_seed_note(&self, _seed: &str, _note: &str) -> Result<(), String> {
        Err("no garden is declared".into())
    }

    /// Ends a session whose folder is gone, and marks it closed by the user for "worktree deleted".
    pub async fn close_session_of_deleted_worktree(&self, _session: &str) -> Result<(), String> {
        Err("sessions cannot be closed from here yet".into())
    }

    pub async fn delete_worktree_on(
        &self,
        host: &str,
        _: DeleteWorktreeMessage,
    ) -> Result<DeleteWorktreeResultMessage, String> {
        Err(format!("machine {host} cannot be asked yet"))
    }

    /// Whether this home is being moved or waits for its enrollment.
    pub fn home_held(&self) -> bool {
        false
    }

    pub async fn machine_vitals(
        &self,
        ctx: &CancelCtx,
        folders: &[String],
    ) -> Result<Vitals, String> {
        let sampler = Sampler::new(self.clock.clone());
        sampler.read(ctx, folders, true).await
    }

    /// The plugins that set the worktree up. No plugin is connected yet, so only recorded ones are known.
    pub fn setup_plugins_of(&self, wt: &Worktree) -> SetupBy {
        SetupBy {
            known: wt.setup.is_some(),
            plugins: wt.setup.clone().unwrap_or_default(),
        }
    }

    /// What the plugins need to set the worktree up again.
    pub async fn capture_worktree_setup(
        &self,
        _: &CancelCtx,
        wt: &Worktree,
        by: &SetupBy,
        _tip: &str,
    ) -> Removal<Vec<PluginSetup>> {
        match by.plugins.first() {
            None => Ok(Vec::new()),
            Some(plugin) => Err(kept(
                &wt.path,
                format!(
                    "plugin {plugin} set it up and is not connected, so its setup could not be saved; try again once it is"
                ),
            )),
        }
    }

    pub async fn restore_worktree_setup(
        &self,
        _: &CancelCtx,
        row: &SavedCheckout,
    ) -> attn_git::Result<()> {
        match row.setup.first() {
            None => Ok(()),
            Some(setup) => {
                let plugin = &setup.plugin;
                let why = format!("plugin {plugin} is not connected");
                Err(attn_git::Error::new(why))
            }
        }
    }

    /// The connected plugins that take part in something, in their order.
    pub fn surface_plugins(&self, _surface: &str) -> Vec<String> {
        Vec::new()
    }

    pub async fn dispatch_worktree_hooks<P: Serialize + Sync>(
        &self,
        _: &CancelCtx,
        _surface: &str,
        _params: &P,
    ) -> attn_git::Result<()> {
        Ok(())
    }

    pub async fn run_worktree_hook<P: Serialize + Sync>(
        &self,
        _: &CancelCtx,
        plugin: &str,
        surface: &str,
        _params: &P,
    ) -> attn_git::Result<()> {
        Err(plugin_not_connected(plugin, surface))
    }

    /// Waits for a plugin that is still starting. None can start yet.
    pub async fn await_surface_handler(
        &self,
        ctx: &CancelCtx,
        plugin: &str,
        surface: &str,
    ) -> attn_git::Result<()> {
        ctx.err()
            .map_or(Ok(()), |err| Err(attn_git::Error::ended(err)))?;
        Err(plugin_not_connected(plugin, surface))
    }

    /// None when no plugin makes worktrees.
    pub async fn dispatch_worktree_create_provider(
        &self,
        _: &CancelCtx,
        _asked: &BeforeCreate,
        _accepts_earlier_worktree: bool,
    ) -> attn_git::Result<Option<ProvidedWorktree>> {
        Ok(None)
    }

    pub fn setup_of_new_worktree(&self, provider: &str) -> Vec<String> {
        let provider = Some(provider).filter(|provider| !provider.is_empty());
        let mut setup: Vec<String> = provider.map(str::to_string).into_iter().collect();
        for hook in self.surface_plugins(AFTER_CREATE) {
            if !setup.contains(&hook) {
                setup.push(hook);
            }
        }
        setup
    }

    pub async fn outpost_name(&self, host: &str) -> String {
        host.into()
    }

    pub async fn repo_info_on(
        &self,
        _: &CancelCtx,
        asked: GetRepoInfoMessage,
    ) -> attn_git::Result<GetRepoInfoResultMessage> {
        Err(not_asked(asked.host.as_deref()))
    }

    pub async fn create_worktree_on(
        &self,
        _: &CancelCtx,
        asked: CreateWorktreeMessage,
    ) -> attn_git::Result<WorktreeCreation> {
        Err(not_asked(asked.host.as_deref()))
    }

    pub async fn create_worktree_from_branch_on(
        &self,
        _: &CancelCtx,
        asked: CreateWorktreeFromBranchMessage,
    ) -> attn_git::Result<WorktreeCreation> {
        Err(not_asked(asked.host.as_deref()))
    }

    pub async fn checkout_inspect_on(
        &self,
        _: &CancelCtx,
        asked: CheckoutInspectMessage,
    ) -> attn_git::Result<CheckoutInspection> {
        Err(not_asked(Some(&asked.host)))
    }

    /// Whether a plugin removed the worktree instead of git.
    pub async fn dispatch_worktree_delete_provider(
        &self,
        _main_repo: &str,
        _path: &str,
        _branch: &str,
    ) -> attn_git::Result<bool> {
        Ok(false)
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
