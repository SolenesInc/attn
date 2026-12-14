use attn_client::FETCH_PR_DETAILS_ID;
use attn_protocol::{FetchPRDetailsMessage, FetchPRDetailsResultMessage, LaunchWorktree, PR};
use rune::Tx;

use super::{Direction, PROJECTS, Spawn, spawn};
use crate::State;

/// Where a pull request's agent starts: a worktree of the pull request's branch in the user's
/// clone of its repository, under the projects directory.
struct Checkout {
    pr: String,
    host: String,
    repo: String,
    local: String,
    agent: String,
    desktop: Option<String>,
    subject: String,
}

impl Checkout {
    fn clone_url(&self) -> String {
        format!("https://{}/{}.git", self.host, self.repo)
    }
}

/// Starts `agent` in a worktree of `pr`'s branch, in the user's clone under the projects
/// directory, on the current desktop. The app fetches the branch name when it is not known yet.
/// One spawn clones or fetches the repository and checks the branch out as the session's
/// launch, which its tile shows.
pub(crate) fn open_in_worktree(state: &mut State, pr: &PR, agent: String, tx: &mut Tx) {
    let Some(projects) = state
        .facts
        .settings
        .get(PROJECTS)
        .map(|dir| dir.trim_end_matches('/'))
    else {
        return;
    };
    let name = pr.repo.rsplit('/').next().unwrap_or(&pr.repo);
    let checkout = Checkout {
        pr: pr.id.clone(),
        host: pr.host.clone(),
        repo: pr.repo.clone(),
        local: format!("{projects}/{name}"),
        agent,
        desktop: state.facts.current_desktop().map(|d| d.id.clone()),
        subject: format!("{name}#{}", pr.number),
    };
    match pr.head_branch.clone().filter(|b| !b.is_empty()) {
        Some(branch) => launch(state, checkout, branch, tx),
        None => fetch_branch(state, checkout, tx),
    }
}

fn fetch_branch(state: &mut State, checkout: Checkout, tx: &mut Tx) {
    let message = FetchPRDetailsMessage {
        id: checkout.pr.clone(),
        ..FetchPRDetailsMessage::new()
    };
    state.ask_as(
        FETCH_PR_DETAILS_ID.to_owned(),
        &message,
        move |state, answer, tx| {
            let fetched = match answer.outcome() {
                Ok(reply) => reply.parse::<FetchPRDetailsResultMessage>(),
                Err(reason) => {
                    return state
                        .window
                        .notify(format!("Failed to fetch PR details. {reason}"), tx);
                }
            };
            let branch = fetched
                .and_then(|r| r.prs)
                .into_iter()
                .flatten()
                .find(|p| p.id == checkout.pr)
                .and_then(|p| p.head_branch)
                .filter(|b| !b.is_empty());
            match branch {
                Some(branch) => launch(state, checkout, branch, tx),
                None => state.window.notify(
                    "PR branch information not available. Refresh PRs to fetch branch details."
                        .into(),
                    tx,
                ),
            }
        },
        tx,
    );
}

/// Opens the branch in a new worktree. With the repository resolver on, the home finds or clones
/// the repository where it routes it, and the launch fetches the branch.
fn launch(state: &mut State, checkout: Checkout, branch: String, tx: &mut Tx) {
    let routed = crate::launcher::routed::enabled(state);
    let (path, clone_url, repository) = if routed {
        (
            String::new(),
            None,
            Some(format!("{}/{}", checkout.host, checkout.repo)),
        )
    } else {
        (checkout.local.clone(), Some(checkout.clone_url()), None)
    };
    spawn(
        state,
        Spawn {
            path,
            agent: checkout.agent,
            yolo: false,
            desktop: checkout.desktop,
            anchor: None,
            direction: Direction::Vertical,
            label: Some(checkout.subject),
            host: None,
            worktree: Some(LaunchWorktree {
                branch: format!("origin/{branch}"),
                existing: Some(true),
                clone_url,
                starting_from: None,
            }),
            repository,
            command: None,
        },
        tx,
    );
}
