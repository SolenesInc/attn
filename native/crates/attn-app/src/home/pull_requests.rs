use std::collections::HashSet;

use attn_client::{REFRESH_PRS_ID, pr_action_id};
use attn_protocol::{
    MergePRMessage, MuteAuthorMessage, MutePRMessage, MuteRepoMessage, PR, PRVisitedMessage,
    RefreshPRsMessage,
};
use attn_ui::system::Spot;
use rune::Tx;

use crate::State;
use crate::dialog::{self, Dialog};
use crate::focus::FocusReturn;
use crate::requests::Answer;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Reviewer,
    BotReviewer,
    Author,
}

impl Role {
    pub const ALL: [Role; 3] = [Role::Reviewer, Role::BotReviewer, Role::Author];

    pub(crate) fn of(pr: &PR) -> Role {
        if pr.role == attn_protocol::PRRole::Author {
            Role::Author
        } else if pr.author.to_lowercase().contains("bot") {
            Role::BotReviewer
        } else {
            Role::Reviewer
        }
    }

    pub fn emoji(self) -> &'static str {
        match self {
            Role::Reviewer => "👀",
            Role::BotReviewer => "🤖",
            Role::Author => "✏️",
        }
    }

    pub(crate) fn said(self) -> &'static str {
        match self {
            Role::Reviewer => "Review requested",
            Role::BotReviewer => "Review requested by a bot",
            Role::Author => "Yours",
        }
    }
}

#[derive(Default)]
pub(crate) struct PullRequests {
    merges: HashSet<String>,
    /// The merged ones, which GitHub may still list as open for a while.
    pub(crate) merged: HashSet<String>,
    refreshing: bool,
}

pub(crate) fn refresh(state: &mut State, tx: &mut Tx) {
    if state.window.pull_requests.refreshing {
        return;
    }
    state.window.pull_requests.refreshing = true;
    state.ask_as(
        REFRESH_PRS_ID.to_owned(),
        &RefreshPRsMessage::new(),
        |state, answer, tx| {
            state.window.pull_requests.refreshing = false;
            if let Err(why) = answer.outcome() {
                state.window.notify(why, tx);
            }
        },
        tx,
    );
}

fn merge(state: &mut State, pr: &str, tx: &mut Tx) {
    let key = pr.to_owned();
    if !state.window.pull_requests.merges.insert(key.clone()) {
        return;
    }
    let id = pr_action_id("merge", pr);
    let answered = move |state: &mut State, answer: Answer, tx: &mut Tx| {
        state.window.pull_requests.merges.remove(&key);
        match answer.outcome() {
            Ok(_) => _ = state.window.pull_requests.merged.insert(key),
            Err(reason) => state.window.notify(reason, tx),
        }
    };
    state.ask_as(
        id,
        &MergePRMessage {
            id: pr.to_owned(),
            method: "squash".into(),
            ..MergePRMessage::new()
        },
        answered,
        tx,
    );
}

pub(crate) fn mute(state: &mut State, pr: &str) {
    let _ = state.daemon.send(&MutePRMessage {
        id: pr.to_owned(),
        ..MutePRMessage::new()
    });
}

pub(crate) fn ask_merge(state: &mut State, pr: &str, button: String, tx: &mut Tx) {
    let back = FocusReturn::Control {
        key: button,
        ring: true,
    };
    let (asked, pr) = (pr.to_owned(), pr.to_owned());
    dialog::open(
        state,
        back,
        move |state| merging(state, &asked),
        move |state, answer, tx| {
            if answer.is_some() {
                merge(state, &pr, tx);
            }
        },
        tx,
    );
}

fn merging(state: &State, id: &str) -> Option<Dialog> {
    let pr = (state.facts.pull_requests.prs.iter())
        .find(|pr| pr.id == id && !state.window.pull_requests.merged.contains(id))?;
    Some(
        Dialog::confirm(format!("Merge PR #{}?", pr.number), "Merge")
            .text("This will merge the pull request and delete the branch."),
    )
}

pub(crate) fn repo_name(repo: &str) -> &str {
    repo.rsplit('/').next().unwrap_or(repo)
}

fn ask_harness(state: &mut State, pr: &PR, spot: Spot, tx: &mut Tx) {
    crate::harness_menu::open(
        state,
        crate::harness_menu::Start::Worktree(Box::new(pr.clone())),
        spot,
        tx,
    );
}

/// Starts a session for the pull request `id` with the harness last picked. To `choose`, or
/// before any pick, opens the menu that asks for one at the `spot` given.
pub(crate) fn start_session(state: &mut State, id: &str, spot: Spot, choose: bool, tx: &mut Tx) {
    let Some(pr) = (state.facts.pull_requests.prs.iter())
        .find(|pr| pr.id == id)
        .cloned()
    else {
        return;
    };
    let last = crate::harness_menu::last_pick(&state.facts.settings, &state.facts.harnesses);
    match last.filter(|_| !choose) {
        Some(agent) => crate::picker::pull_request::open_in_worktree(state, &pr, agent, tx),
        None => ask_harness(state, &pr, spot, tx),
    }
}

pub(crate) fn open(state: &mut State, id: &str, url: &str, tx: &mut Tx) {
    visit(state, id);
    crate::markdown::links::open_held(state, url, tx.mods(), tx);
}

fn visit(state: &mut State, pr: &str) {
    let _ = state.daemon.send(&PRVisitedMessage {
        id: pr.to_owned(),
        ..PRVisitedMessage::new()
    });
}

pub(crate) fn mute_author(state: &mut State, author: &str) {
    let _ = state.daemon.send(&MuteAuthorMessage {
        author: author.to_owned(),
        ..MuteAuthorMessage::new()
    });
}

pub(crate) fn mute_repo(state: &mut State, repo: &str) {
    let _ = state.daemon.send(&MuteRepoMessage {
        repo: repo.to_owned(),
        ..MuteRepoMessage::new()
    });
}
