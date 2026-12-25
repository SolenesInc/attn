//! What Go printed in internal/daemon/rust_machines_values_test.go.

use std::time::{Duration, UNIX_EPOCH};

use serde::Deserialize;

use super::*;
use crate::machines::machine_ws;

#[derive(Deserialize)]
struct Values {
    processes: Vec<Case>,
    links: Vec<[String; 3]>,
}

#[derive(Deserialize)]
struct Case {
    table: Vec<Row>,
    window_ns: u64,
    owners: Vec<MachineProcessOwner>,
    roots: HashMap<i32, usize>,
    asked: MachineProcessesMessage,
    arranged: serde_json::Value,
    hides: MachineProcessesMessage,
    foreign: Vec<bool>,
    shown: serde_json::Value,
}

#[derive(Deserialize)]
struct Row {
    pid: i32,
    parent: i32,
    started_ns: u64,
    name: String,
    command: String,
    user: String,
    cpu_cores: f64,
    ended_cores: f64,
    memory: u64,
    unreadable: bool,
}

fn values() -> Values {
    serde_json::from_str(include_str!("../../../testdata/machines.json")).unwrap()
}

/// As text and back, so that 1 and 1.0 are one number.
fn normal(value: impl serde::Serialize) -> serde_json::Value {
    fn whole(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Number(n) => *value = serde_json::json!(n.as_f64()),
            serde_json::Value::Array(items) => items.iter_mut().for_each(whole),
            serde_json::Value::Object(fields) => fields.values_mut().for_each(whole),
            _ => {}
        }
    }
    let mut value = serde_json::to_value(value).unwrap();
    whole(&mut value);
    value
}

#[test]
fn processes_are_arranged_and_hidden_from_other_profiles_as_in_go() {
    for (i, case) in values().processes.into_iter().enumerate() {
        let process = |row: Row| Process {
            pid: row.pid,
            parent: row.parent,
            started: UNIX_EPOCH + Duration::from_nanos(row.started_ns),
            name: row.name,
            command: row.command,
            user: row.user,
            cpu_cores: row.cpu_cores,
            ended_cores: row.ended_cores,
            memory: row.memory,
            unreadable: row.unreadable,
        };
        let table = ProcessTable {
            processes: case.table.into_iter().map(process).collect(),
            window: Duration::from_nanos(case.window_ns),
        };
        let owners: Vec<Owner> = case.owners.into_iter().map(Arc::new).collect();
        let roots = case.roots.into_iter();
        let roots = roots.map(|(pid, at)| (pid, owners[at].clone())).collect();
        let arranged = arrange(&table, &roots, &case.asked);
        assert_eq!(normal(&arranged), normal(case.arranged), "case {i}");
        let shown = redact(arranged, &case.foreign, &case.hides);
        assert_eq!(normal(shown), normal(case.shown), "case {i}, hidden");
    }
}

#[test]
fn a_machine_that_is_not_the_home_is_asked_only_for_what_is_its_own() {
    for [cmd, field, refused] in values().links {
        let asked = machine_ws::Asked {
            attach_policy: Some(field.clone()),
            key: Some(field),
        };
        let said = machine_ws::refusal(&cmd, &asked).unwrap_or("<nil>".into());
        assert_eq!(said, refused, "{cmd}");
    }
}
