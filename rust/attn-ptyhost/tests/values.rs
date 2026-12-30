//! What this crate answers, against recorded answers.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::collections::BTreeMap;
use std::fs;

use attn_ptyhost::harnesshost::{self, Exit};
use attn_ptyhost::ptyhost::*;
use attn_ptyhost::ptyworker::*;
use attn_rt::files::here;
use attn_rt::golang::{json, parse_rfc3339, rfc3339_nano};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

type Answers = BTreeMap<String, String>;

struct Go(BTreeMap<String, Answers>);

impl Go {
    fn read() -> Go {
        Go(serde_json::from_str(include_str!("../testdata/values.json")).unwrap())
    }

    fn agrees(&mut self, name: &str, answer: impl Fn(&str) -> String) {
        let asked = self.0.remove(name);
        for (question, want) in asked.unwrap_or_else(|| panic!("Go prints no {name}")) {
            assert_eq!(answer(&question), want, "{name} of {question:?}");
        }
    }
}

fn or_refusal(answer: Result<String, String>) -> String {
    answer.unwrap_or_else(|why| format!("refused: {why}"))
}

fn again<T: DeserializeOwned + Serialize>(text: &str) -> String {
    json(&serde_json::from_str::<T>(text).unwrap()).unwrap()
}

fn read_and_written(name: &str, text: &str) -> String {
    match name {
        "ResponseEnvelope" => again::<ResponseEnvelope>(text),
        "EventEnvelope" => again::<EventEnvelope>(text),
        "HelloParams" => again::<HelloParams>(text),
        "HelloResult" => again::<HelloResult>(text),
        "InfoResult" => again::<InfoResult>(text),
        "AttachResult" => again::<AttachResult>(text),
        "ScreenSnapshotResult" => again::<ScreenSnapshotResult>(text),
        "AttachParams" => again::<AttachParams>(text),
        "InputParams" => again::<InputParams>(text),
        "ResizeParams" => again::<ResizeParams>(text),
        "ResizeResult" => again::<ResizeResult>(text),
        "SignalParams" => again::<SignalParams>(text),
        "SetThemeParams" => again::<SetThemeParams>(text),
        "KittyImageParams" => again::<KittyImageParams>(text),
        "KittyImageResult" => again::<KittyImageResult>(text),
        "ReadTextParams" => again::<ReadTextParams>(text),
        "HandoverParams" => again::<HandoverParams>(text),
        "HandoverResult" => again::<HandoverResult>(text),
        "SpawnParams" => again::<SpawnParams>(text),
        "CommitParams" => again::<CommitParams>(text),
        "SpawnResult" => again::<SpawnResult>(text),
        "HostInfoResult" => again::<HostInfoResult>(text),
        "RegistryEntry" => again::<RegistryEntry>(text),
        "HostRegistry" => again::<HostRegistry>(text),
        "ArtifactReceipt" => again::<ArtifactReceipt>(text),
        "Exit" => again::<Exit>(text),
        name => panic!("no message {name}"),
    }
}

#[test]
fn this_crate_answers_as_go() {
    let mut go = Go::read();

    let empty = go.0.remove("messages.empty").unwrap();
    let full = go.0["messages.full"].clone();
    // Go writes null for a list that it never made, and an empty list is written here.
    let lists = |text: &str| {
        text.replace("\"attempts\":null", "\"attempts\":[]")
            .replace("\"session_ids\":null", "\"session_ids\":[]")
    };
    go.agrees("messages.full", |name| read_and_written(name, &full[name]));
    for (name, text) in &empty {
        for read in [&text[..], "{}"] {
            assert_eq!(read_and_written(name, read), lists(text), "empty {name}");
        }
    }
    go.agrees("request", |params| {
        let request = RequestEnvelope {
            kind: "req".into(),
            id: "a-1".into(),
            method: "input".into(),
            session_id: String::new(),
            params: Some(serde_json::from_str::<Value>(params).unwrap()),
        };
        json(&request).unwrap()
    });

    go.agrees("paths", |root| {
        let paths = [
            attn_ptyhost::ptyhost::root(root, "d-1"),
            registry_dir(root, "d-1"),
            session_registry_path(root, "d-1", "s 1"),
            host_registry_dir(root, "d-1"),
            host_registry_path(root, "d-1", "i1"),
            log_path(root, "d-1"),
            artifacts_dir(root, "d-1"),
            artifact_path(root, "a1"),
            harnesshost::root(root, "d-1"),
            harnesshost::agent_dir(root, "d-1", "a"),
            harnesshost::journal_path(root),
            harnesshost::exit_path(root),
        ];
        json(&paths).unwrap()
    });
    go.agrees("socket_names", |name| {
        or_refusal(socket_path_in("/data/sock", name))
    });
    go.agrees("socket_roots", |root| {
        let fits = |path: String| {
            let limit = if cfg!(target_os = "linux") { 108 } else { 104 };
            json(&[path.len() == limit - 1, path.ends_with(".sock")]).unwrap()
        };
        or_refusal(socket_path_in(root, &"0123456789".repeat(12)).map(fits))
    });
    go.agrees("socket_inside", |path| {
        or_refusal(validate_socket_path_in("/data/sock/", path).map(|()| "inside".into()))
    });

    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name).to_str().unwrap().to_string();
    go.agrees("artifact_ids", |content| {
        fs::write(at("binary"), content).unwrap();
        or_refusal(here(|fs| hash_artifact(fs, &at("binary"))))
    });
    go.agrees("changed", |_| {
        fs::write(at("binary"), "a").unwrap();
        let changed = here(|fs| import_artifact(fs, &at("kept"), &at("binary"), "other"));
        assert_eq!(changed, Err(ImportError::Changed));
        assert_eq!(fs::read_dir(at("kept/other")).unwrap().count(), 0);
        ImportError::Changed.to_string()
    });
    go.agrees("written", |_| {
        let receipt = ArtifactReceipt {
            reason: "<no>".into(),
            checked_at: parse_rfc3339("2026-12-24T13:00:00.12Z").unwrap(),
            ..ArtifactReceipt::default()
        };
        let entry = RegistryEntry {
            version: 1,
            cwd: "/a&b".into(),
            ..RegistryEntry::default()
        };
        here(|fs| write_artifact_receipt(fs, dir.path().to_str().unwrap(), "a1", &receipt))
            .unwrap();
        here(|fs| write_registry_atomic(fs, &at("r/s.json"), &entry)).unwrap();
        let written = |name: &str| fs::read_to_string(at(name)).unwrap();
        written("a1/receipt.json") + &written("r/s.json")
    });
    let folder = at("folder");
    go.agrees("refused", |what| {
        let inside = |name: &str| format!("{folder}/{name}");
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(inside("a1/attn-pty-host/full")).unwrap();
        fs::create_dir_all(inside("s.json.tmp")).unwrap();
        let said = here(|fs| match what {
            "hash no file" => hash_artifact(fs, &inside("none")).unwrap_err(),
            "hash a folder" => hash_artifact(fs, &folder).unwrap_err(),
            "import a folder" => {
                let imported = import_artifact(fs, &folder, &folder, "a1");
                imported.unwrap_err().to_string()
            }
            "write a record over a folder" => {
                let entry = RegistryEntry::default();
                write_registry_atomic(fs, &inside("s.json"), &entry).unwrap_err()
            }
            "read no record" => {
                let read = read_registry(fs, &inside("none.json"));
                read.unwrap_err().to_string()
            }
            "read a folder as a record" => {
                read_registry(fs, &inside("a1")).unwrap_err().to_string()
            }
            what => panic!("nothing refuses {what}"),
        });
        said.replace(dir.path().to_str().unwrap(), "T")
    });
    go.agrees("checked_at", |time| {
        fs::write(at("a1/receipt.json"), format!("{{\"checked_at\":{time}}}")).unwrap();
        let read = here(|fs| read_artifact_receipt(fs, dir.path().to_str().unwrap(), "a1"));
        read.map_or("refused".into(), |receipt| rfc3339_nano(receipt.checked_at))
    });
    assert!(go.0.is_empty(), "not compared: {:?}", go.0.keys());
}

#[test]
fn an_artifact_is_kept_once_and_can_run() {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name).to_str().unwrap().to_string();
    fs::write(at("binary"), "#!/bin/sh\necho ran").unwrap();
    let id = here(|fs| hash_artifact(fs, &at("binary"))).unwrap();
    let kept = here(|fs| import_artifact(fs, &at("kept"), &at("binary"), &id)).unwrap();
    fs::remove_file(at("binary")).unwrap();
    let again = here(|fs| import_artifact(fs, &at("kept"), &at("binary"), &id));
    assert_eq!(again.as_ref(), Ok(&kept));
    let ran = std::process::Command::new(&kept.path).output().unwrap();
    assert_eq!(ran.stdout, b"ran\n");
    assert_eq!(
        here(|fs| stored_artifact_ids(fs, &at("kept"))),
        std::slice::from_ref(&id)
    );
    here(|fs| remove_artifact(fs, &at("kept"), &id)).unwrap();
    here(|fs| remove_artifact(fs, &at("kept"), &id)).unwrap();
    assert_eq!(here(|fs| stored_artifact(fs, &at("kept"), &id)), None);
}
