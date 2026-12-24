//! Go's internal/github.

mod answer;
mod client;
mod discovery;
mod limiter;
mod merge_queue;
mod readiness;
mod registry;
mod spend;
mod transport;
mod version;

#[cfg(test)]
mod corpus;

pub use client::{
    BUDGET_TIMER, Client, LogFunc, MergedPullRequest, PrDetails, PullRequestSnapshot, RateLimit,
    ci_status_from_mergeable_state, git_https_authorization_header,
};
pub use discovery::{HostInfo, discover_hosts, get_token_for_host};
pub use readiness::{
    QueryTransport, Variables, fetch_pull_request_feedback, fetch_pull_request_readiness,
};
pub use registry::ClientRegistry;
pub use transport::MOCK_GATEWAY_ENV;
pub use version::{check_gh_version, install_hint, require_gh_version, upgrade_hint};
