use std::path::{Path, PathBuf};
use std::process::Command;

use attn_protocol::{
    Session, SessionRegisteredMessage, SessionState, SettleTurnMessage, SnoozeTurnMessage,
};
use jiff::Timestamp;

use crate::{App, CLAUDE, Client, World};

pub fn register_sessions(world: &World, client: &Client, ids: &[&str]) {
    for id in ids {
        client.inject_session(Session {
            id: attn_protocol::SessionID::new(*id),
            label: (*id).into(),
            directory: world.path(id).to_str().unwrap().into(),
            agent: CLAUDE.into(),
            state: SessionState::Launching,
            ..Session::default()
        });
    }
}

pub fn queried_session(client: &Client, id: &str) -> Session {
    let mut listed = client.query().into_iter();
    let found = listed.find(|session| session.id.as_str() == id);
    found.unwrap_or_else(|| panic!("session {id} is not listed"))
}

pub fn snooze_until(app: &App, session: &str, until: Timestamp) {
    app.send(&SnoozeTurnMessage {
        session_id: attn_protocol::SessionID::new(session),
        until: until.to_string(),
        ..SnoozeTurnMessage::new()
    });
}

/// Settles the turn that the session owes.
pub fn settle_turn(app: &App, session: &str) {
    let settle = SettleTurnMessage {
        session_id: attn_protocol::SessionID::new(session),
        request_id: Some(format!("settle-{session}")),
        ..SettleTurnMessage::new()
    };
    let answers =
        |answer: &serde_json::Value| answer["request_id"] == *settle.request_id.as_ref().unwrap();
    let answer = app.request(&settle, "command_outcome", answers);
    assert_eq!(answer["outcome"], "ok", "{answer}");
}

pub fn await_successor(app: &App, predecessor: &str) -> Session {
    let succeeds = |registered: &SessionRegisteredMessage| {
        registered
            .session
            .succeeds
            .as_ref()
            .map(attn_protocol::SessionID::as_str)
            == Some(predecessor)
    };
    app.await_event("session_registered", succeeds).session
}

/// A git repository of the person's own, with one commit.
pub fn git_repository(world: &World, name: &str) -> PathBuf {
    let repo = world.path(name);
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "--quiet", "--initial-branch=main"]);
    git(
        &repo,
        &["commit", "--quiet", "--allow-empty", "-m", "first"],
    );
    repo
}

/// The branches of the repository, by name.
pub fn branches(repo: &Path) -> Vec<String> {
    let listed = git(repo, &["branch", "--format=%(refname:short)"]);
    listed.lines().map(String::from).collect()
}

/// Runs git as the person, and answers what it printed.
pub fn git(repo: &Path, args: &[&str]) -> String {
    let mut git = Command::new("git");
    git.env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap());
    git.envs([
        ("GIT_CONFIG_GLOBAL", "/dev/null"),
        ("GIT_CONFIG_NOSYSTEM", "1"),
        ("GIT_AUTHOR_NAME", "Test"),
        ("GIT_AUTHOR_EMAIL", "test@example.com"),
        ("GIT_COMMITTER_NAME", "Test"),
        ("GIT_COMMITTER_EMAIL", "test@example.com"),
    ]);
    let ran = git.current_dir(repo).args(args).output().unwrap();
    assert!(ran.status.success(), "git {args:?}: {ran:?}");
    String::from_utf8(ran.stdout).unwrap()
}
