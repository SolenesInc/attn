//! What this crate answers, against recorded answers.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::collections::BTreeMap;
use std::fs;

use attn_foundation::launchcontract::UnattendedLaunchSpec;
use attn_harness::harness::environ;
use attn_machine::login_shell::read_login_shell_env;
use attn_rt::CancelCtx;
use attn_rt::files::here;
use attn_rt::golang::json;
use attn_terminals::pty::{self, Machine};
use attn_terminals::ptybackend;
use attn_test_programs::write_program;
use serde::Deserialize;
use tokio::process::Command;

type Answers = BTreeMap<String, String>;

struct Go(BTreeMap<String, Answers>);

impl Go {
    fn read() -> Go {
        Go(serde_json::from_str(include_str!("../testdata/values.json")).unwrap())
    }

    fn agrees(&self, name: &str, answer: impl Fn(&str) -> String) {
        for (question, want) in &self.0[name] {
            assert_eq!(&answer(question), want, "{name} of {question:?}");
        }
    }
}

fn or_refusal(answer: Result<String, String>) -> String {
    answer.unwrap_or_else(|why| format!("refused: {why}"))
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Launch {
    env: Option<Vec<String>>,
    host_name: String,
    #[serde(rename = "ID")]
    id: String,
    #[serde(rename = "CWD")]
    cwd: String,
    agent: String,
    agent_login_shell: bool,
    agent_argv: Option<Vec<String>>,
    shell: String,
    agent_env: Option<Vec<String>>,
    #[serde(rename = "ExternalCWD")]
    external_cwd: String,
    daemon_env: Option<Vec<String>>,
    login_shell_env: Option<Vec<String>>,
}

fn launched(question: &str) -> Result<String, String> {
    let asked: Launch = serde_json::from_str(question).unwrap();
    let mut env = vec!["ATTN_WRAPPER_PATH=/bin/sh".to_string()];
    env.extend(asked.env.unwrap_or_default());
    let machine = Machine {
        env,
        attn: "/bin/sh".into(),
        login_shell: "/bin/bash".into(),
    };
    let opts = pty::SpawnOptions {
        host_name: asked.host_name,
        id: asked.id,
        cwd: asked.cwd,
        agent: asked.agent,
        agent_login_shell: asked.agent_login_shell,
        agent_argv: asked.agent_argv.unwrap_or_default(),
        shell: asked.shell,
        agent_env: asked.agent_env.unwrap_or_default(),
        external_cwd: asked.external_cwd,
        daemon_env: asked.daemon_env.unwrap_or_default(),
        login_shell_env: asked.login_shell_env.unwrap_or_default(),
    };
    here(|fs| {
        let known = |name: &str| ["claude", "codex", "pi", "opencode"].contains(&name);
        let prepared = pty::prepare_launch(fs, &machine, &opts, known, |_| {})?;
        let mut said = json(&prepared.agent).unwrap();
        for attempt in &prepared.attempts {
            let (text, overlay) = (json(attempt).unwrap(), &attempt.cleanup_dir);
            if overlay.is_empty() {
                said += &format!("\n{text}");
                continue;
            }
            said += &format!("\n{}", text.replace(overlay, "OVERLAY"));
            let files = fs::read_dir(overlay).unwrap();
            let names = files.map(|file| file.unwrap().file_name().into_string().unwrap());
            let mut names: Vec<String> = names.collect();
            names.sort();
            for name in names {
                let content = fs::read_to_string(format!("{overlay}/{name}")).unwrap();
                said += &format!("\n{name}: {content}");
            }
        }
        Ok(said)
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Spawn {
    #[serde(rename = "CWD")]
    cwd: String,
    #[serde(rename = "ExternalCWD")]
    external_cwd: String,
    agent: String,
    yolo_mode: bool,
    auto_approve: bool,
    approval_route: String,
    model: String,
    effort: String,
    executable: String,
    unattended_launch: UnattendedLaunchSpec,
}

fn checked(question: &str) -> Result<String, String> {
    let asked: Spawn = serde_json::from_str(question).unwrap();
    let options = ptybackend::SpawnOptions {
        id: "t".into(),
        cwd: asked.cwd,
        external_cwd: asked.external_cwd,
        agent: asked.agent,
        yolo_mode: asked.yolo_mode,
        auto_approve: asked.auto_approve,
        approval_route: asked.approval_route,
        model: asked.model.into(),
        effort: asked.effort,
        executable: asked.executable,
        unattended_launch: asked.unattended_launch,
        ..ptybackend::SpawnOptions::default()
    };
    let accepted = here(|fs| options.validate(fs));
    accepted
        .map(|()| "accepted".into())
        .map_err(|err| err.to_string())
}

#[tokio::test(flavor = "multi_thread")]
async fn terminals_are_launched_as_go_launches_them() {
    let go = Go::read();
    go.agrees("launch", |question| or_refusal(launched(question)));
    go.agrees("spawn_options", |question| or_refusal(checked(question)));
    let env = ["A=b", "PATH=/no/such/folder::/bin", "PATH=/other"].map(String::from);
    go.agrees("command_path", |command| {
        let found = here(|fs| pty::resolve_command_path(fs, command, &env));
        json(&(found.as_deref().unwrap_or_default(), found.is_some())).unwrap()
    });
    go.agrees("shell_integration", |shell| {
        let off = |env: &[&str]| {
            let env: Vec<String> = env.iter().map(ToString::to_string).collect();
            here(|fs| pty::shell_integration_expected(fs, shell, &env))
        };
        let (unset, empty) = (off(&[]), off(&["ATTN_NO_SHELL_INTEGRATION="]));
        json(&[unset, empty, off(&["ATTN_NO_SHELL_INTEGRATION=1"])]).unwrap()
    });
}

const FIRST_START: &str = "first-start";

#[tokio::test(flavor = "multi_thread")]
async fn a_login_shells_environment_is_read_as_go_reads_it() {
    for (body, want) in &Go::read().0["login_shell_env"] {
        let dir = tempfile::tempdir().unwrap();
        let shell = dir.path().join("shell");
        let script = format!("#!/bin/sh\n[ \"$1\" = {FIRST_START} ] && exit\n{body}\n");
        write_program(&shell, script, 0o755);
        let first = Command::new(&shell).arg(FIRST_START).status();
        assert!(first.await.unwrap().success());
        let env = read_login_shell_env(
            &CancelCtx::background(),
            shell.to_str().unwrap(),
            &environ(),
        )
        .await;
        let answer = or_refusal(env.map(|env| json(&env).unwrap()));
        assert_eq!(&answer, want, "a login shell that runs {body:?}");
    }
}
