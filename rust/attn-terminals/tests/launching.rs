#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use attn_rt::files;
use attn_terminals::pty::{Machine, SpawnOptions, prepare_launch};

#[test]
fn a_launch_dropped_on_a_thread_of_its_own_leaves_no_startup_files() {
    let machine = Machine {
        login_shell: "/bin/sh".into(),
        ..Machine::default()
    };
    let opts = SpawnOptions {
        cwd: "/".into(),
        agent: "shell".into(),
        ..SpawnOptions::default()
    };
    let prepared = files::here(|fs| prepare_launch(fs, &machine, &opts, |_| false, |_| {}));
    let prepared = prepared.unwrap();
    let attempts = prepared.attempts.iter();
    let dirs: Vec<String> = attempts
        .map(|attempt| attempt.cleanup_dir.clone())
        .filter(|dir| !dir.is_empty())
        .collect();
    assert!(!dirs.is_empty());

    drop(prepared);

    let left = dirs.iter().filter(|dir| std::fs::exists(dir).unwrap());
    assert_eq!(left.count(), 0);
}
