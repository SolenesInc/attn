//! The methods that this crate and those below it give to types of other crates.

pub(crate) use attnd_api::interfaces::{
    agents::AgentsInterface as _, asks::AsksInterface as _, crew::CrewInterface as _,
    daemon::DaemonInterface as _, delegation::DelegationInterface as _,
    garden::GardenInterface as _, machines::MachinesInterface as _, plugins::PluginsInterface as _,
    sessions::SessionsInterface as _, terminals::TerminalsInterface as _,
};
pub(crate) use attnd_api::prelude::*;

pub(crate) use crate::awaited::DaemonMethods as _;
pub(crate) use crate::checkout_keys::DaemonMethods as _;
pub(crate) use crate::checkout_machine::DaemonMethods as _;
pub(crate) use crate::git_domain_helpers::DaemonMethods as _;
pub(crate) use crate::git_operation::{DaemonMethods as _, RunningGitOperationMethods as _};
pub(crate) use crate::github_hosts::GitHubMethods as _;
pub(crate) use crate::launch_worktree::DaemonMethods as _;
pub(crate) use crate::machine_pick::DaemonMethods as _;
pub(crate) use crate::pr_details::LaunchFetchMethods as _;
pub(crate) use crate::repository_places::DaemonMethods as _;
pub(crate) use crate::repository_resolve::DaemonMethods as _;
pub(crate) use crate::repository_start::DaemonMethods as _;
pub(crate) use crate::session_pull_request_refresh::DaemonMethods as _;
pub(crate) use crate::session_pull_requests::DaemonMethods as _;
pub(crate) use crate::worktree::{
    DaemonMethods as _, DeleteOptionsMethods as _, WorktreeRequestMethods as _,
};
pub(crate) use crate::worktree_machine::DaemonMethods as _;
pub(crate) use crate::worktree_recovery::{DaemonMethods as _, WorktreeAccessMethods as _};
pub(crate) use crate::worktree_registry::DaemonMethods as _;
pub(crate) use crate::worktree_removal_preview::DaemonMethods as _;
pub(crate) use crate::worktree_removed::DaemonMethods as _;
pub(crate) use crate::worktree_saved::{
    DaemonMethods as _, KeptCheckoutMethods as _, RemovalFailureMethods as _,
};
pub(crate) use crate::worktree_surface::{DaemonMethods as _, SessionDirectoriesMethods as _};
pub(crate) use crate::worktree_sweep::DaemonMethods as _;
pub(crate) use crate::worktree_sweep_policy::DaemonMethods as _;
pub(crate) use crate::worktree_sweep_start::DaemonMethods as _;
pub(crate) use crate::worktree_unrecoverable::DaemonMethods as _;
pub(crate) use crate::worktree_work::DaemonMethods as _;
pub(crate) use crate::ws_pr::DaemonMethods as _;
