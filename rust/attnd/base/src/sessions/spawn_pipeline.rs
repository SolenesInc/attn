use std::sync::Arc;
use std::time::SystemTime;

use attn_documents::bot::Bot;
use attn_foundation::launchcontract::UnattendedLaunchSpec;
use attn_foundation::launchmodel::LaunchModel;
use attn_garden::profiles::Profile;
use attn_git::checkout::Admission;
use attn_git::checkout_coordinator::CheckoutLease;
use attn_git::repository_places::FoundRepository;
use attn_harness::Error;
use attn_harness::harness::{Kind, Lifetime};
use attn_protocol::{Session, SessionID, SpawnSessionMessage};
use attn_rt::BoxFuture;
use attn_store::TerminalCommand;

use crate::asks::ask_command_runs::AskCommandOpen;
use crate::repositories::launch_worktree::LaunchedWorktree;
use crate::sessions::launch::Step;
use crate::sessions::session_profile::{LaunchPlacement, Placed};
use attnd_state::daemon::websocket::WsClient;
use attnd_state::terminals::pty_size_owner::ClientId;

pub type BeforeTerminal = Arc<dyn Fn() -> BoxFuture<Result<(), Error>> + Send + Sync>;

/// What a caller inside the daemon decides of a start, which no client can ask for.
#[derive(Clone, Default)]
pub struct SpawnPolicy {
    pub command: Option<TerminalCommand>,
    pub install_workflow_skill: bool,
    pub require_workflow_skill: bool,
    pub parent_session_id: String,
    /// The agent that opened this terminal, itself or from a terminal of its own.
    pub opened_by_agent: SessionID,
    pub launch_placement: Option<LaunchPlacement>,
    pub unattended_launch: UnattendedLaunchSpec,
    pub approval_route: String,
    pub preserve_approval_route: bool,
    pub user_started: bool,
    /// Opens a closed session again.
    pub from_ledger: bool,
    pub starts_launching: bool,
    pub only_if_hidden: bool,
    /// Goes on with a launch that is stored.
    pub resumes_launch: bool,
    pub before_terminal: Option<BeforeTerminal>,
    pub start: Option<Admission>,
    pub requester: Option<Arc<WsClient>>,
    /// The app's window or the phone whose size the terminal of an ask's command block takes.
    pub opener: Option<ClientId>,
    pub bot: Option<Bot>,
    pub off_desktop: bool,
    /// The model of another session that this one is to run on, listed or not.
    pub recorded_model: LaunchModel,
}

pub struct SpawnRequest {
    pub msg: SpawnSessionMessage,
    pub policy: SpawnPolicy,
    /// None until the launch has decided it.
    pub model: Option<LaunchModel>,
    pub agent: String,
    pub from_plugin: bool,
    pub is_shell: bool,
    pub kind: Kind,
    pub initial_prompt: String,
    pub profile: Profile,
    pub placement: Option<LaunchPlacement>,
    pub placed: Placed,
    pub existing: Option<Session>,
    pub cwd: String,
    pub resolved_cwd: String,
    pub started_at: SystemTime,
    pub resume_session_id: String,
    pub parent_session_id: String,
    pub lifetime: Lifetime,
    pub terminal: String,
    pub adds_terminal: bool,
    pub starts_new: bool,
    /// The store has the launch, so that a restart or the user can go on with it.
    pub recorded: bool,
    pub steps: Vec<Step>,
    /// The repository that the start named instead of a folder.
    pub repository: Option<FoundRepository>,
    pub worktree: Option<LaunchedWorktree>,
    pub lease: Option<CheckoutLease>,
    pub ask_command: Option<AskCommandOpen>,
}

pub fn deref(text: &Option<String>) -> &str {
    text.as_deref().unwrap_or_default()
}

impl SpawnRequest {
    pub fn chat(&self) -> bool {
        self.kind == Kind::Chat
    }

    pub fn host(&self) -> &str {
        deref(&self.msg.host)
    }
}
