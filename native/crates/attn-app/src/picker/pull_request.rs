use attn_client::FETCH_PR_DETAILS_ID;
use attn_protocol::{FetchPRDetailsMessage, FetchPRDetailsResultMessage, LaunchWorktree, PR};
use rune::Tx;

use super::{Direction, Spawn, spawn};
use crate::State;

struct Checkout {
    pr: String,
    repository: String,
    agent: String,
    desktop: Option<String>,
    subject: String,
}

pub(crate) fn open_in_worktree(state: &mut State, pr: &PR, agent: String, tx: &mut Tx) {
    let name = pr.repo.rsplit('/').next().unwrap_or(&pr.repo);
    let checkout = Checkout {
        pr: pr.id.clone(),
        repository: format!("{}/{}", pr.host, pr.repo),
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

fn launch(state: &mut State, checkout: Checkout, branch: String, tx: &mut Tx) {
    spawn(
        state,
        Spawn {
            kind: None,
            path: String::new(),
            agent: checkout.agent,
            yolo: None,
            desktop: checkout.desktop,
            anchor: None,
            direction: Direction::Vertical,
            label: Some(checkout.subject),
            host: None,
            worktree: Some(LaunchWorktree {
                branch: format!("origin/{branch}"),
                existing: Some(true),
                starting_from: None,
            }),
            repository: Some(checkout.repository),
            command: None,
        },
        tx,
    );
}
