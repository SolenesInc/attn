use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_foundation::who::Address;
use attn_garden::garden::Execution;
use attn_git::Result as GitResult;
use attn_git::checkout::{Admission, Target};
use attn_git::checkout_coordinator::{CheckoutKey, CheckoutLease};
use attn_git::git::{BranchInfo, Identity};
use attn_git::git_executor::GitTask;
use attn_git::prreadiness::{Mode, OwnComments};
use attn_git::repository_places::FoundRepository;
use attn_git::worktree_maintenance::ForegroundProtection;
use attn_harness::Error;
use attn_protocol::{
    CheckoutInspectMessage, CheckoutInspection, DelegateCheckout, DeleteWorktreeMessage,
    DeleteWorktreeResultMessage, LaunchStep, MachineClones, RepositoryPlacement, Session,
    SessionID, SessionPullRequest, SpawnSessionMessage,
};
use attn_rt::CancelCtx;
use attn_store::{SavedCheckout, SessionPullRequestRecord, SetupPlugins, StoreError, Worktree};

use crate::repositories::launch_worktree::WorktreeLaunch;
use attnd_base::repositories::launch_worktree::{LaunchedWorktree, WorktreeStep};
use attnd_base::repositories::machine_pick::{AskOffer, RoutedPick};
use attnd_base::repositories::repository_places::NamedRepository;
use attnd_base::repositories::repository_resolve::Progress;
use attnd_base::repositories::worktree::DeleteOptions;
use attnd_base::repositories::worktree_recovery::WorktreeAccess;
use attnd_base::repositories::worktree_saved::{Removal, SavedReturn};
use attnd_base::sessions::spawn_pipeline::{SpawnPolicy, SpawnRequest};
use attnd_macros::interface;
use attnd_state::daemon::Daemon;

#[interface(repositories)]
pub trait RepositoriesInterface {
    async fn github_hosts_looked_for(&self);
    async fn worktree_in_git(&self, ctx: &CancelCtx, path: &str) -> Option<Worktree>;
    async fn ready_directory(&self, cwd: &str) -> Result<String, String>;
    async fn checkout_key_for_path(&self, path: &str) -> CheckoutKey;
    async fn shared_checkout_key(&self, ctx: &CancelCtx, dir: &str) -> CheckoutKey;
    async fn resolve_caller_host(
        &self,
        source: &str,
        requested: Option<&str>,
    ) -> GitResult<String, HandlerError>;
    async fn inspect_checkout(
        &self,
        ctx: &CancelCtx,
        msg: CheckoutInspectMessage,
    ) -> GitResult<CheckoutInspection>;
    async fn inspect_remote_checkout(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        host: &str,
        cwd: &str,
    ) -> GitResult<CheckoutInspection>;
    async fn require_checkout(
        self: &Arc<Self>,
        host: &str,
        cwd: &str,
        requested: Option<&DelegateCheckout>,
    ) -> GitResult<CheckoutInspection>;
    fn delegation_execution(
        &self,
        session: &str,
        host: &str,
        agent: &str,
        inspection: &CheckoutInspection,
    ) -> Execution;
    async fn admit_start(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        subject: &str,
        target: Target,
    ) -> GitResult<Admission>;
    async fn admit_present(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        subject: &str,
        host: &str,
        cwd: &str,
    ) -> GitResult<Admission>;
    fn admission_machine(&self, host: &str) -> String;
    fn admitted_directory(
        &self,
        admission: &Admission,
        subject: &str,
        host: &str,
    ) -> GitResult<String>;
    async fn branch_at_launch(&self, ctx: &CancelCtx, dir: &str) -> GitResult<BranchInfo>;
    async fn read_branch_info(
        &self,
        ctx: &CancelCtx,
        task: GitTask,
        dir: &str,
    ) -> GitResult<BranchInfo>;
    async fn ref_exists(
        &self,
        ctx: &CancelCtx,
        task: GitTask,
        repo: &str,
        name: &str,
    ) -> GitResult<bool>;
    fn new_launch_worktree(&self, host: &str) -> LaunchedWorktree;
    async fn launch_worktree_steps(
        &self,
        launch: &WorktreeLaunch<'_>,
    ) -> Vec<(LaunchStep, WorktreeStep)>;
    async fn run_worktree_step(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        launch: &mut WorktreeLaunch<'_>,
        step: &WorktreeStep,
    ) -> GitResult<()>;
    async fn remove_dropped_launch_worktree(
        self: &Arc<Self>,
        id: &str,
        worktree: &LaunchedWorktree,
        host: &str,
    );
    async fn route_repository(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &Identity,
        offers: Option<AskOffer<'_>>,
        pool: Option<&[String]>,
        tie_to: &str,
    ) -> Result<RoutedPick, HandlerError>;
    async fn delegation_repository(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        text: &str,
        host: &str,
        explicit: bool,
    ) -> Result<NamedRepository, HandlerError>;
    fn require_repository_resolver(&self) -> Result<(), HandlerError>;
    async fn repository_machine_name(&self, host: &str) -> String;
    fn last_scan(&self, host: &str) -> Option<MachineClones>;
    async fn place_repository(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        found: FoundRepository,
        host: &str,
        reuse_branch: &str,
        progress: Progress<'_>,
    ) -> Result<RepositoryPlacement, String>;
    async fn route_repository_start(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        msg: &mut SpawnSessionMessage,
        policy: &SpawnPolicy,
    ) -> Result<Option<FoundRepository>, Error>;
    async fn repository_step_label(&self, found: &FoundRepository, host: &str) -> String;
    async fn find_launch_repository(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        req: &mut SpawnRequest,
        index: usize,
    ) -> Result<(), Error>;
    async fn pull_request_watch_profiles(&self, pr_id: &str) -> Vec<String>;
    async fn pull_request_own_comments(&self, profile: &str) -> OwnComments;
    async fn watch_session_pull_request(
        &self,
        rec: &SessionPullRequestRecord,
        seed: &str,
        mode: &Mode,
        reviewer: &str,
    ) -> Result<(), HandlerError>;
    async fn stop_seed_pull_request_watches(&self, seed: &str) -> Result<(), HandlerError>;
    async fn stop_pull_request_watch(
        &self,
        address: &Address,
        pr_id: &str,
    ) -> Result<bool, StoreError>;
    async fn publish_membership_changed(&self, pr_id: &str, session: &SessionID);
    async fn record_session_pull_request(
        self: &Arc<Self>,
        rec: &SessionPullRequestRecord,
    ) -> Result<(), HandlerError>;
    async fn session_pull_request_identity(
        &self,
        caller: &SessionID,
        session: &SessionID,
        url: &str,
    ) -> Result<SessionPullRequestRecord, HandlerError>;
    async fn show_pull_requests(&self, sessions: &mut [Session]);
    async fn session_pull_requests_to(
        &self,
        session: &SessionID,
        addresses: &[Address],
    ) -> Vec<SessionPullRequest>;
    async fn register_created_worktree(
        &self,
        main_repo: &str,
        path: &str,
        branch: &str,
        setup: SetupPlugins,
    );
    async fn delete_worktree(
        self: &Arc<Self>,
        asked: DeleteWorktreeMessage,
        access: &WorktreeAccess,
    ) -> DeleteWorktreeResultMessage;
    async fn checkout_of_branch(
        &self,
        ctx: &CancelCtx,
        row: &SavedCheckout,
    ) -> GitResult<Option<String>>;
    async fn forget_missing_worktree(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        wt: &Worktree,
        opts: &DeleteOptions,
        lease: CheckoutLease,
    ) -> Removal<()>;
    async fn require_finished_checkout(&self, path: &str) -> GitResult<()>;
    async fn require_finished_checkout_claimed(&self, path: &str) -> GitResult<()>;
    async fn saved_return_for(
        &self,
        repo: &str,
        root: &str,
        branch: &str,
    ) -> GitResult<SavedReturn>;
    async fn saved_return_for_claimed(
        &self,
        repo: &str,
        root: &str,
        branch: &str,
    ) -> GitResult<SavedReturn>;
    async fn prepare_restore_path_claimed(&self, path: &str) -> GitResult<SavedReturn>;
    async fn check_saved_tip(
        &self,
        ctx: &CancelCtx,
        row: &SavedCheckout,
    ) -> GitResult<Option<String>>;
    async fn restore_saved_checkout(
        &self,
        protection: &ForegroundProtection,
        row: &SavedCheckout,
        lease: &CheckoutLease,
    ) -> GitResult<()>;
    async fn fetch_pr_details_on_connect(&self);
}
