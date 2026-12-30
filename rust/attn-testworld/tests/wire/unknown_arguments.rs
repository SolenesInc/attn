#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fmt::Debug;
use std::path::Path;

use attn_protocol::{CreateWorktreeMessage, CreateWorktreeResultMessage};
use attn_testworld::{App, World, git_repository};

const WORKTREE: &str = "usage: attn worktree list";

#[test]
fn a_command_of_the_running_daemon_with_an_argument_it_does_not_know_changes_nothing() {
    let mut w = World::with_fake_terminals();
    let app = w.app();
    let repo = git_repository(&w, "shop");
    let [here, saved] = ["here", "saved"].map(|branch| worktree(&app, &repo, branch));
    done(&w, &["worktree", "delete", &saved]);
    let there = || [&here, &saved].map(|path| Path::new(path).exists());
    assert_eq!(there(), [true, false]);

    for (command, help) in [
        (&["worktree", "delete", &here][..], WORKTREE),
        (&["worktree", "restore", &saved], WORKTREE),
        (&["worktree", "discard", &saved], WORKTREE),
        (&["worktree", "keep", &here], WORKTREE),
        (&["worktree", "unkeep", &here], WORKTREE),
        (&["worktree", "refresh"], WORKTREE),
        (&["home", "rollback"], "rollback [--json]"),
    ] {
        assert_does_nothing(&w, command, help, &there);
    }
    for verb in ["delete", "restore", "discard", "keep", "unkeep"] {
        let ran = w.attn(&["worktree", verb, ""], "");
        assert_eq!(there(), [true, false], "after a blank {verb}: {ran:?}");
        assert!(!ran.accepted, "a blank {verb}: {ran:?}");
        let usage = format!("usage: attn worktree {verb} ");
        assert!(ran.stderr.starts_with(&usage), "a blank {verb}: {ran:?}");
    }

    done(&w, &["worktree", "restore", &saved]);
    done(&w, &["worktree", "delete", &here]);
    assert_eq!(there(), [false, true]);
}

#[test]
fn a_command_on_the_data_folder_with_an_argument_it_does_not_know_changes_nothing() {
    let mut w = World::with_fake_terminals();
    w.stop();
    let enrollment = w.data().join("enrollment.json");
    let far = r#"{"role":"outpost","home_id":"h-00000000000000000000000000000001"}"#;
    std::fs::write(&enrollment, far).unwrap();
    let kept = || {
        let names = std::fs::read_dir(w.data()).unwrap();
        let names = names.map(|entry| entry.unwrap().file_name().into_string().unwrap());
        let replaced = names.filter(|name| name.starts_with("home.db.pre-restore"));
        (
            std::fs::read_to_string(&enrollment).unwrap(),
            replaced.count(),
        )
    };

    for (command, help) in [
        (&["enrollment", "leave"][..], "usage: attn enrollment"),
        (&["db", "restore"], "usage: attn db"),
        (&["db", "restore", "latest"], "usage: attn db"),
    ] {
        assert_does_nothing(&w, command, help, &kept);
    }

    done(&w, &["enrollment", "leave"]);
    done(&w, &["db", "restore", "latest"]);
    assert_ne!(kept().1, 0);
    w.start();
}

fn assert_does_nothing<T: PartialEq + Debug>(
    w: &World,
    command: &[&str],
    help: &str,
    state: &dyn Fn() -> T,
) {
    let before = state();
    for argument in ["--help", "-h", "--dry-run", "surplus"] {
        let command = [command, &[argument]].concat();
        let ran = w.attn(&command, "");
        assert_eq!(state(), before, "after attn {command:?}: {ran:?}");
        if ["--help", "-h"].contains(&argument) {
            assert!(ran.accepted, "attn {command:?}: {ran:?}");
            assert!(ran.stdout.starts_with(help), "attn {command:?}: {ran:?}");
        } else {
            assert!(!ran.accepted, "attn {command:?}: {ran:?}");
            let named = argument.trim_start_matches('-');
            assert!(ran.stderr.contains(named), "attn {command:?}: {ran:?}");
        }
    }
}

fn done(w: &World, command: &[&str]) {
    let ran = w.attn(command, "");
    assert!(ran.accepted, "attn {command:?}: {ran:?}");
}

fn worktree(app: &App, repo: &Path, branch: &str) -> String {
    let made: CreateWorktreeResultMessage = app.request(
        &CreateWorktreeMessage {
            main_repo: repo.to_str().unwrap().into(),
            branch: branch.into(),
            ..CreateWorktreeMessage::new()
        },
        "create_worktree_result",
        |_| true,
    );
    made.path.unwrap_or_else(|| panic!("{:?}", made.error))
}
