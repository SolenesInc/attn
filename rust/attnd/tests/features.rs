//! Asks the attnd of this build what its features register.
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::process::{Command, Stdio};

use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
struct Registered {
    machine_commands: BTreeSet<String>,
    reread: BTreeMap<String, Vec<Result<(Value, Value), String>>>,
    steps: BTreeMap<String, bool>,
    checked_settings: BTreeMap<String, bool>,
    catalog_problems: Option<String>,
    legacy_catalog_commands: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Printed {
    call: [Value; 2],
    answer: [Value; 2],
}

#[expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
fn attnd_bin() -> std::path::PathBuf {
    if let Some(path) = std::env::var_os("CARGO_BIN_EXE_attnd").filter(|path| !path.is_empty()) {
        return std::path::PathBuf::from(path);
    }
    let name = format!("attnd{}", std::env::consts::EXE_SUFFIX);
    if let Ok(exe) = std::env::current_exe()
        && let Some(sibling) = exe
            .ancestors()
            .skip(1)
            .take(5)
            .map(|dir| dir.join(&name))
            .find(|path| path.is_file())
    {
        return sibling;
    }
    std::path::PathBuf::from(env!("CARGO_BIN_EXE_attnd"))
}

#[expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
fn registered(printed: &BTreeMap<String, Printed>) -> Registered {
    let written = printed.iter().map(|(cmd, Printed { call, answer })| {
        let written = serde_json::json!({"call": call, "answer": answer});
        (cmd.clone(), written)
    });
    let question = Value::Object(written.collect()).to_string();
    let mut attnd = Command::new(attnd_bin())
        .arg("registered-features")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let asked = attnd.stdin.take().unwrap().write_all(question.as_bytes());
    let answered = attnd.wait_with_output().unwrap();
    let said = String::from_utf8_lossy(&answered.stderr);
    assert!(answered.status.success(), "{}: {said}", answered.status);
    asked.unwrap();
    serde_json::from_slice(&answered.stdout).unwrap()
}

/// The value without what a machine of either build reads as nothing.
fn said(value: &Value) -> Value {
    let nothing = |value: &Value| match value {
        Value::Null => true,
        Value::Bool(yes) => !yes,
        Value::Number(number) => number.as_f64() == Some(0.0),
        Value::String(text) => text.is_empty(),
        Value::Array(items) => items.is_empty(),
        Value::Object(fields) => fields.is_empty(),
    };
    match value {
        Value::Object(fields) => {
            let fields = fields
                .iter()
                .map(|(name, value)| (name.clone(), said(value)));
            Value::Object(fields.filter(|(_, value)| !nothing(value)).collect())
        }
        Value::Array(items) => items.iter().map(said).collect(),
        other => other.clone(),
    }
}

#[test]
fn a_machine_of_the_go_build_and_this_one_read_each_others_commands() {
    const PRINTED: &str = include_str!("../testdata/machine_commands.json");
    let printed: BTreeMap<String, Printed> = serde_json::from_str(PRINTED).unwrap();
    let here = registered(&printed);
    let mut wrong = Vec::new();
    let both = printed
        .iter()
        .filter(|(cmd, _)| here.machine_commands.contains(*cmd));
    for (cmd, Printed { call, answer }) in both {
        let reread = &here.reread[cmd];
        assert_eq!(reread.len(), call.len(), "{cmd}");
        for ((call, answer), reread) in call.iter().zip(answer).zip(reread) {
            match reread {
                Err(err) => wrong.push(format!("{cmd}: {err}")),
                Ok(reread) => {
                    for (go, rust) in [(call, &reread.0), (answer, &reread.1)] {
                        if said(go) != said(rust) {
                            wrong.push(format!("{cmd}: Go {go}\n  this build {rust}"));
                        }
                    }
                }
            }
        }
    }
    let go: BTreeSet<String> = printed.into_keys().collect();
    for cmd in here.machine_commands.difference(&go) {
        wrong.push(format!(
            "{cmd}: only this build runs it for another machine"
        ));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn every_command_step_and_checked_setting_has_a_feature() {
    let here = registered(&BTreeMap::new());
    assert!(!here.steps.is_empty() && !here.checked_settings.is_empty());
    for (name, has_feature) in here.steps.iter().chain(&here.checked_settings) {
        assert!(has_feature, "{name}");
    }
    if let Some(problems) = here.catalog_problems {
        panic!("{problems}");
    }
}

#[test]
fn legacy_catalog_commands_match_the_shrinking_allowlist() {
    const ALLOWLIST: &str = include_str!("../testdata/legacy_catalog_commands.txt");
    let listed: Vec<&str> = ALLOWLIST.lines().collect();
    for pair in listed.windows(2) {
        assert!(
            pair[0] < pair[1],
            "legacy_catalog_commands.txt is not strictly sorted: {:?} before {:?}",
            pair[0],
            pair[1]
        );
    }
    let mut expected = BTreeSet::new();
    for line in &listed {
        assert!(
            !line.is_empty(),
            "legacy_catalog_commands.txt has a blank line"
        );
        expected.insert((*line).to_string());
    }
    let here = registered(&BTreeMap::new());
    let actual: BTreeSet<String> = here.legacy_catalog_commands.into_iter().collect();
    let added: Vec<_> = actual.difference(&expected).cloned().collect();
    let stale: Vec<_> = expected.difference(&actual).cloned().collect();
    assert!(
        added.is_empty() && stale.is_empty(),
        "legacy catalog commands drifted from rust/attnd/testdata/legacy_catalog_commands.txt:\n  new catalog_legacy commands (migrate to Features::catalog instead): {added:?}\n  stale allowlist entries (remove from legacy_catalog_commands.txt): {stale:?}"
    );
}
