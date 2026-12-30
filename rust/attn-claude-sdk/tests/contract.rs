//! Each dispatch table of the port holds one row per row of its kind in the SDK's manifest, under the family that the
//! row's classification names. A release that adds an option, a method or a frame fails here until a table has it.

#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

use attn_claude_sdk::claudesdk::*;
use serde::Deserialize;

fn corpus_dir() -> PathBuf {
    PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_else(|| env!("CARGO_MANIFEST_DIR").into()),
    )
    .join("../../internal/sdkparity/corpus")
}

#[derive(Deserialize)]
struct Manifest {
    rows: Vec<Row>,
}

#[derive(Deserialize)]
struct Row {
    id: String,
}

#[derive(Clone)]
struct Class {
    family: String,
    sendable: bool,
}

fn matches(pattern: &str, id: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    let Some(mut rest) = id.strip_prefix(parts[0]) else {
        return false;
    };
    for part in &parts[1..parts.len() - 1] {
        let Some(at) = rest.find(part) else {
            return false;
        };
        rest = &rest[at + part.len()..];
    }
    rest.ends_with(parts[parts.len() - 1])
}

/// Each manifest row's class. An exact line beats a glob, as in sdkparity.Classify.
fn classes() -> BTreeMap<String, Class> {
    let manifest = fs::read(corpus_dir().join("manifest.json")).expect("the manifest");
    let manifest: Manifest = serde_json::from_slice(&manifest).expect("the manifest is JSON");
    let mut exact = BTreeMap::new();
    let mut globs = Vec::new();
    for file in fs::read_dir(corpus_dir().join("classification")).expect("the classification") {
        let path = file.expect("a classification file").path();
        let family = path.file_stem().expect("a family").to_string_lossy();
        for line in fs::read_to_string(&path).expect("a family's lines").lines() {
            let mut fields = line.split_whitespace();
            let (Some(pattern), Some(status)) = (fields.next(), fields.next()) else {
                continue;
            };
            let class = Class {
                family: family.to_string(),
                sendable: !matches!(status, "not-ported" | "not-applicable"),
            };
            if pattern.contains('*') {
                globs.push((pattern.to_string(), class));
            } else {
                exact.insert(pattern.to_string(), class);
            }
        }
    }
    let class_of = |id: &str| {
        let glob = || globs.iter().find(|(pattern, _)| matches(pattern, id));
        exact
            .get(id)
            .or_else(|| glob().map(|(_, class)| class))
            .unwrap_or_else(|| panic!("{id} has no classification line"))
            .clone()
    };
    let rows = manifest.rows.into_iter();
    rows.map(|row| (row.id.clone(), class_of(&row.id)))
        .collect()
}

fn check(
    table: &str,
    want: BTreeSet<&str>,
    got: &[(&str, &str)],
    classes: &BTreeMap<String, Class>,
) {
    let held: BTreeSet<&str> = got.iter().map(|(row, _)| *row).collect();
    assert_eq!(
        held, want,
        "{table}: its rows, and the manifest's of its kind"
    );
    assert_eq!(held.len(), got.len(), "{table}: a row stands twice");
    for (row, family) in got {
        assert_eq!(
            classes[*row].family, *family,
            "{table}: the family of {row}"
        );
    }
}

#[test]
fn each_table_holds_the_manifests_rows_of_its_kind() {
    let classes = classes();
    let rows = |prefixes: &[&str], keep: fn(&Class) -> bool| -> BTreeSet<&str> {
        classes
            .iter()
            .filter(|(id, class)| prefixes.iter().any(|p| id.starts_with(p)) && keep(class))
            .map(|(id, _)| id.as_str())
            .collect()
    };
    let any = |_: &Class| true;
    let sendable = |class: &Class| class.sendable;

    let stdout: Vec<_> = STDOUT_TABLE.iter().map(|r| (r.row, r.family)).collect();
    check(
        "STDOUT_TABLE",
        rows(&["wire.stdout:", "capture.stdout:"], any),
        &stdout,
        &classes,
    );
    for row in STDOUT_TABLE {
        assert_eq!(
            row.row.split_once(':').map(|(_, kind)| kind),
            Some(row.kind)
        );
    }

    let argv = ARGV_TABLE.iter();
    let argv: Vec<_> = argv
        .flat_map(|r| r.rows.iter().map(|row| (*row, r.family)))
        .collect();
    let mut want = rows(&["capture.argv:"], sendable);
    want.extend(["member:Options.executableArgs", "member:Options.extraArgs"]);
    check("ARGV_TABLE", want, &argv, &classes);

    let env: Vec<_> = ENV_TABLE.iter().map(|r| (r.row, r.family)).collect();
    check("ENV_TABLE", rows(&["capture.env:"], any), &env, &classes);

    let fields: Vec<_> = INITIALIZE_TABLE.iter().map(|f| (f.row, f.family)).collect();
    const REQUEST: &str = "member:SDKControlInitializeRequest.";
    let mut want = rows(&[REQUEST], any);
    want.retain(|id| !id[REQUEST.len()..].contains('.'));
    check("INITIALIZE_TABLE", want, &fields, &classes);

    let methods: Vec<_> = METHOD_TABLE.iter().map(|r| (r.row, r.family)).collect();
    check(
        "METHOD_TABLE",
        rows(&["member:Query."], sendable),
        &methods,
        &classes,
    );

    const INITIALIZE: &str = "wire.control_request:initialize";
    let inbound = INBOUND_TABLE.iter().map(|r| (r.row, r.family));
    let outbound = OUTBOUND_TABLE.iter().map(|r| (r.row, r.family));
    let mut control: Vec<_> = inbound.chain(outbound).collect();
    control.push((INITIALIZE, &classes[INITIALIZE].family));
    check(
        "INBOUND_TABLE, OUTBOUND_TABLE and begin",
        rows(
            &["wire.control_request:", "capture.control_request:"],
            sendable,
        ),
        &control,
        &classes,
    );
    for row in OUTBOUND_TABLE {
        assert_eq!(
            row.row.split_once(':').map(|(_, sub)| sub),
            Some(row.subtype)
        );
    }
}
