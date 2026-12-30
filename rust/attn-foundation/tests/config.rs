#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::path::Path;
use std::process::Command;

use attn_foundation::{config, launchenv, toolhome};
use attn_rt::files::{Fs, Outside, here};
use attn_test_programs::write_program;
use serde_json::{Value, json};

/// Names the file that this binary, run again with the environment of one case, writes its answers to.
const ANSWERS: &str = "FOUNDATION_ANSWERS";
const ROOT: &str = "FOUNDATION_ROOT";
const SESSION_BINARY: &str = "$ROOT/app/bin/attn";

#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct Case {
    name: String,
    env: BTreeMap<String, String>,
    folders: Option<Vec<String>>,
    dirs: Vec<String>,
    owner_only_dirs: Vec<String>,
    files: Option<BTreeMap<String, String>>,
    want: BTreeMap<String, Value>,
}

/// Runs under a name that no test binary has, so the paths of an instance resolve as they do for a user.
struct Machine {
    dir: tempfile::TempDir,
}

impl Machine {
    fn new() -> Machine {
        let this = std::env::current_exe().unwrap();
        let dir = tempfile::tempdir_in(this.parent().unwrap()).unwrap();
        fs::hard_link(this, dir.path().join("asker")).unwrap();
        Machine { dir }
    }

    fn root(&self) -> String {
        let root = self.dir.path().join("root");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir(&root).unwrap();
        fs::canonicalize(root).unwrap().to_str().unwrap().into()
    }

    fn ask(
        &self,
        test: &str,
        root: &str,
        env: &BTreeMap<String, String>,
    ) -> BTreeMap<String, Value> {
        let answers = self.dir.path().join("answers.json");
        let asker = Command::new(self.dir.path().join("asker"))
            .args([test, "--exact", "--nocapture"])
            .env_clear()
            .envs(env)
            .env(ANSWERS, &answers)
            .env(ROOT, root)
            .output()
            .unwrap();
        assert!(asker.status.success(), "{asker:?}");
        let answers = fs::read_to_string(answers).unwrap();
        serde_json::from_str(&answers).unwrap()
    }
}

fn plant(case: &Case, concrete: &dyn Fn(&str) -> String) {
    let folder = |path: &str, mode| {
        let mut how = fs::DirBuilder::new();
        how.recursive(true).mode(mode).create(path).unwrap();
    };
    for path in case.folders.iter().flatten() {
        match concrete(path).split_once(" -> ") {
            Some((link, to)) => symlink(to, link).unwrap(),
            None => folder(&concrete(path), 0o700),
        }
    }
    case.dirs
        .iter()
        .for_each(|dir| folder(&concrete(dir), 0o755));
    let own = case.owner_only_dirs.iter();
    own.for_each(|dir| folder(&concrete(dir), 0o700));
    for (path, content) in case.files.iter().flatten() {
        let path = concrete(path);
        folder(Path::new(&path).parent().unwrap().to_str().unwrap(), 0o755);
        write_program(&path, concrete(content), 0o755);
    }
}

fn answer(test: fn(&Outside, &str) -> BTreeMap<String, Value>) -> bool {
    let Ok(file) = std::env::var(ANSWERS) else {
        return false;
    };
    let answers = here(|fs| test(fs, &std::env::var(ROOT).unwrap()));
    fs::write(file, serde_json::to_string(&answers).unwrap()).unwrap();
    true
}

/// The corpus that the CLI's own copy of these rules is held to.
#[test]
fn an_instance_is_routed_as_go_routes_it() {
    fn answers(fs: &Outside, _: &str) -> BTreeMap<String, Value> {
        let instance = config::instance();
        let mut banner = Vec::new();
        config::print_instance_banner(fs, &mut banner);
        let banner = String::from_utf8(banner).unwrap();
        let banner = (!instance.is_empty()).then(|| banner.trim_end_matches('\n').to_string());
        let answers = json!({
            "instance": instance,
            "label": config::instance_label(),
            "data_dir": config::data_dir(),
            "socket_path": config::socket_path(),
            "config_path": config::config_path(),
            "port": config::ws_port(fs),
            "banner": banner,
            "validate_instance": config::validate_instance().err(),
            "validate_routing": config::validate_instance_routing(fs).err(),
        });
        serde_json::from_value(answers).unwrap()
    }
    if answer(answers) {
        return;
    }
    let machine = Machine::new();
    let corpus = include_str!("../../../cli/testdata/instance.jsonl");
    for line in corpus.lines() {
        let mut case: Case = serde_json::from_str(line).unwrap();
        let root = machine.root();
        let home = format!("{root}/user");
        let concrete = |text: &str| text.replace("$ROOT", &root).replace("$HOME", &home);
        plant(&case, &concrete);
        case.env.entry("HOME".into()).or_insert(home.clone());
        let env = case
            .env
            .iter()
            .map(|(name, value)| (name.clone(), concrete(value)));
        let got = machine.ask(
            "an_instance_is_routed_as_go_routes_it",
            &root,
            &env.collect(),
        );
        for (question, want) in case.want {
            let want = want
                .as_str()
                .map_or(want.clone(), |text| concrete(text).into());
            // The corpus writes the root of a case in short form where it lies in the user's home.
            let got = got[&question]
                .as_str()
                .map_or(got[&question].clone(), |text| {
                    text.replace("~/", &format!("{home}/")).into()
                });
            let want = want.as_str().map_or(want.clone(), |text| {
                text.replace("~/", &format!("{home}/")).into()
            });
            assert_eq!(got, want, "{question} of {:?}", case.name);
        }
    }
}

fn told<T: std::fmt::Display>(answer: Result<T, impl std::fmt::Display>) -> String {
    match answer {
        Ok(answer) => answer.to_string(),
        Err(err) => format!("error: {err}"),
    }
}

fn of_instance(fs: &Fs, instance: &str) -> [(String, Value); 2] {
    let app = config::app_path_for_instance(instance);
    let about = [
        told(config::normalize_instance_name(instance)),
        config::data_dir_for_instance(instance),
        config::socket_path_for_instance(instance),
        config::ws_port_for_instance(fs, instance),
        config::mock_github_port_for_instance(instance),
        config::bundle_identifier_for_instance(instance),
        config::app_name_for_instance(instance),
        config::deep_link_scheme_for_instance(instance),
        config::app_lock_path_for_instance(instance),
    ];
    let tree = [
        app.clone(),
        config::app_executable_for_instance(fs, instance),
        config::app_daemon_binary_for_instance(instance),
        config::app_cli_binary_for_instance(instance),
        config::build_identity_in_tree(&app),
        config::app_local_data_dir_for_instance(instance),
    ];
    [
        (format!("of instance {instance}"), about.join("\n").into()),
        (
            format!("linux app of instance {instance}"),
            tree.join("\n").into(),
        ),
    ]
}

#[test]
fn the_environment_is_read_as_go_reads_it() {
    fn answers(fs: &Outside, root: &str) -> BTreeMap<String, Value> {
        let below = |path: &str| format!("{root}{path}");
        let holding = |port, except| config::instances_holding_ws_port(fs, port, except);
        let holders = [holding("23456", "a2"), holding("9849", "x")]
            .concat()
            .join(" ");
        let pprof = config::pprof_addr();
        let ok = |answer: Result<(), String>| told(answer.map(|()| "ok"));
        let collapsed = ["/home", "/home/x", "/homes"];
        let collapsed = collapsed
            .map(|path| config::collapse_home(&below(path)))
            .join(" ");
        let mut answers = json!({
            "instance_label": config::instance_label(),
            "deep_link_scheme": config::deep_link_scheme(),
            "data_dir": config::data_dir(),
            "config_path": config::config_path(),
            "plugin_dir": config::plugin_dir(),
            "db_path": config::db_path(),
            "socket_path": config::socket_path(),
            "pid_path": config::pid_path(),
            "log_path": config::log_path(),
            "conversations_dir": config::conversations_dir(),
            "ws_port": config::ws_port(fs),
            "ws_bind_address": config::ws_bind_address(),
            "browser_host_token": config::browser_host_token(fs),
            "client_token": config::client_token(fs),
            "client_token_path": config::client_token_path(),
            "debug_level": (config::debug_level() as u8).to_string(),
            "pprof_addr": format!("{} {}", pprof.clone().unwrap_or_default(), pprof.is_some()),
            "analytics_ingest_url": config::analytics_ingest_url(),
            "analytics_ingest_off_reason": config::analytics_ingest_off_reason().unwrap_or_default(),
            "typesafe_url": config::typesafe_url(),
            "brout_listen": config::brout_listen(),
            "harness_notebook_root": config::harness_notebook_root(),
            "instance_origin_worktree": config::instance_origin_worktree(fs, &below("/home/.attn")),
            "session_marker_home": config::session_marker_env(fs, &below("/link/.attn"))[0],
            "collapse_home": collapsed,
            "validate_instance_routing": ok(config::validate_instance_routing(fs)),
            "validate_daemon_isolation": ok(config::validate_daemon_isolation(fs, &below("/else/attn.sock"))),
            "validate_session_home": ok(config::validate_session_home(fs)),
            "require_within_harness": ok(config::require_within_harness(fs, "notebook", &below("/other/n"))),
            "instances_holding_ws_port": holders,
            "data_dir_is_foreign": told(config::data_dir_is_foreign(fs)),
        });
        let questions = answers.as_object_mut().unwrap();
        if !(config::env(toolhome::ENV_VAR) + &config::env(toolhome::SCRATCH_ENV_VAR)).is_empty() {
            questions.insert("toolhome".into(), told(toolhome::dir()).into());
        }
        if !config::env("ATTN_WRAPPER_PATH").is_empty() {
            let attn = launchenv::active_attn_executable(fs);
            questions.insert("active_attn_executable".into(), attn.into());
        }
        let too_long = "a".repeat(17);
        for instance in ["", "default", "dev", " Agent7 ", "bad_name", &too_long] {
            questions.extend(of_instance(fs, instance));
        }
        let port = |instance| config::ws_port_for_instance(fs, instance);
        let claimed = told(config::claim_ws_port_for_instance(fs, "agent7"));
        let claimed = format!("{claimed} {}", port("agent7"));
        questions.insert("zz claim_ws_port".into(), claimed.into());
        let kept = told(config::keep_ws_port_for_instance(fs, "a9", "31000"));
        questions.insert(
            "zz keep_ws_port".into(),
            format!("{kept} {}", port("a9")).into(),
        );
        serde_json::from_value(answers).unwrap()
    }
    if answer(answers) {
        return;
    }
    let machine = Machine::new();
    let cases = include_str!("../testdata/config.json");
    let cases: BTreeMap<String, Case> = serde_json::from_str(cases).unwrap();
    let ask = |root: &str, env: &BTreeMap<String, String>| {
        machine.ask("the_environment_is_read_as_go_reads_it", root, env)
    };
    for (name, mut case) in cases {
        let root = machine.root();
        let concrete = |text: &str| text.replace("$ROOT", &root);
        let session_binary = (SESSION_BINARY.to_string(), "#!/bin/sh".to_string());
        case.files.get_or_insert_default().extend([session_binary]);
        plant(&case, &concrete);
        let env = case
            .env
            .iter()
            .map(|(name, value)| (name.clone(), concrete(value)));
        let got = ask(&root, &env.collect());
        assert_eq!(got.len(), case.want.len(), "{name}");
        let asker = fs::canonicalize(machine.dir.path().join("asker")).unwrap();
        for (question, want) in case.want {
            if question.starts_with("linux") && !cfg!(target_os = "linux") {
                continue;
            }
            let want = want
                .as_str()
                .unwrap()
                .replace("$BINARY", asker.to_str().unwrap());
            assert_eq!(got[&question], concrete(&want), "{question} of {name:?}");
        }
    }
}

#[test]
fn a_client_token_is_made_once_and_only_its_owner_reads_it() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("a/b");
    let token = || here(|fs| config::ensure_client_token(fs, data.to_str().unwrap())).unwrap();
    let first = token();
    assert_eq!(first.len(), 64);
    assert_eq!(token(), first);
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&data.join(config::CLIENT_TOKEN_FILE)), 0o600);
    assert_eq!(mode(&data), 0o700);
}

#[test]
fn a_test_never_reaches_the_real_data_folder() {
    if std::env::var(ANSWERS).is_ok() {
        config::data_dir();
        return;
    }
    let test = Command::new(std::env::current_exe().unwrap())
        .args([
            "a_test_never_reaches_the_real_data_folder",
            "--exact",
            "--nocapture",
        ])
        .env_clear()
        .env(ANSWERS, "none")
        .output()
        .unwrap();
    assert!(!test.status.success());
    let said = String::from_utf8_lossy(&test.stderr);
    assert!(
        said.contains("ATTN_DATA_DIR is not set under cargo test"),
        "{said}"
    );
}
