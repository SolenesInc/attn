#![allow(clippy::disallowed_methods)]

use std::fs;
use std::path::{Path, PathBuf};

use attn_protocol::{DelegateAssignment, DelegateCheckout, DelegateMessage, DelegateResultMessage};
use attn_testworld::{App, CLAUDE, World, git, git_repository};

const BRIEF: &str = "Add a discount field";

#[test]
fn a_delegation_stopped_once_its_worktree_is_made_goes_on_in_that_worktree() {
    let mut w = World::new(&[CLAUDE]);
    let (repo, worktree) = shop(&w);
    fs::write(repo.join("price.txt"), "10").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "--quiet", "-m", "price"]);
    w.restart_crashing_at("delegation-worktree-made");
    w.app().send(&delegation(&repo));
    w.await_crash();
    let price = worktree.join("price.txt");
    fs::remove_file(&price).expect("the stop came before the worktree");

    w.start();
    let app = w.app();
    let answer = delegate(&app, &repo);
    assert!(answer.success, "{:?}", answer.error);
    let sessions = w.client().query();
    let folders: Vec<&str> = sessions.iter().map(|s| s.directory.as_str()).collect();
    assert_eq!(folders, [worktree.to_str().unwrap()]);
    assert_eq!(fs::read_to_string(&price).unwrap(), "10");
    let listed = git(&repo, &["worktree", "list", "--porcelain"]);
    assert!(!listed.contains("locked"), "still locked: {listed}");
}

fn shop(w: &World) -> (PathBuf, PathBuf) {
    let repo = git_repository(w, "shop");
    (repo, w.path("shop--discount"))
}

fn delegation(repo: &Path) -> DelegateMessage {
    DelegateMessage {
        request_id: "discount".into(),
        cwd: repo.to_str().unwrap().into(),
        agent: Some(CLAUDE.into()),
        assignment: DelegateAssignment {
            kind: "new".into(),
            brief: Some(BRIEF.into()),
            ..DelegateAssignment::default()
        },
        checkout: Some(DelegateCheckout {
            kind: "new_worktree".into(),
            branch: "discount".into(),
            from: Some("main".into()),
            ..DelegateCheckout::default()
        }),
        ..DelegateMessage::new()
    }
}

fn delegate(app: &App, repo: &Path) -> DelegateResultMessage {
    app.request(&delegation(repo), "delegate_result", |_| true)
}
