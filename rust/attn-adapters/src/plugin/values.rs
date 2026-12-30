//! What this directory answers, against recorded values.

use std::collections::BTreeMap;
use std::fmt::{Debug, Display};

use attn_rt::files::Fs;
use attn_rt::golang::{duration_string, quote};
use attn_rt::{files, gojson};
use serde::de::DeserializeOwned;

use super::registration::log_value;
use super::registration::{normalize_agent, surfaces_with_timeouts, valid_capabilities};
use super::rpc::{FirstFrame, first_frame};
use super::skill_dirs::{self, SkillDir};
use attn_git::rebuildable::{Claim, pin_rebuildable};

type Answers = BTreeMap<String, String>;

gojson::from_json! {
    struct Surfaces {
        surfaces: Vec<String>,
        timeouts: BTreeMap<String, Option<i64>>,
    }
}

fn read<T: DeserializeOwned>(question: &str) -> T {
    gojson::parse(question.as_bytes()).unwrap()
}

fn go_map<V: Display>(values: impl IntoIterator<Item = (String, V)>) -> String {
    let shown = values
        .into_iter()
        .map(|(name, value)| format!("{name}:{value}"));
    format!("map[{}]", shown.collect::<Vec<_>>().join(" "))
}

fn told<E: Debug + Display>(answer: Result<String, E>) -> String {
    answer.unwrap_or_else(|why| why.to_string())
}

fn frame(frame: &str) -> String {
    match first_frame(frame.as_bytes()) {
        FirstFrame::Command => "a command".into(),
        FirstFrame::Refused { id, why } => {
            let id = if id.is_empty() { "null" } else { id.text() };
            let why = why.split_once(": ").map_or(&*why, |(what, _)| what);
            format!("{id} refused: {why}")
        }
        FirstFrame::Hello { id, hello } => {
            let surfaces: Vec<String> = hello.surfaces.iter().map(|name| quote(name)).collect();
            let timeouts = hello.surface_timeouts_ms.into_iter();
            let timeouts = timeouts.map(|(name, ms)| (name, ms.unwrap_or_default()));
            format!(
                "{} {} {} {} [{}] {}",
                id.text(),
                quote(&hello.name),
                quote(&hello.version),
                hello.generation,
                surfaces.join(" "),
                go_map(timeouts)
            )
        }
    }
}

fn surfaces(question: &str) -> String {
    let asked: Surfaces = read(question);
    let limits = surfaces_with_timeouts(&asked.surfaces, &asked.timeouts);
    let shown = |(name, limit)| (name, duration_string(limit));
    told(limits.map(|limits| go_map(limits.into_iter().map(shown))))
}

fn skills_folder(question: &str) -> String {
    let dir: SkillDir = read(question);
    let env = |name: &str| {
        let value = match name {
            "SET" => "/set/here",
            "BLANK" => "  ",
            "PADDED" => " /padded ",
            "RELATIVE" => "here",
            _ => "",
        };
        value.to_string()
    };
    let valid = dir.validate();
    told(valid.map(|()| skill_dirs::resolve(&[dir], &env, "/home/a").join(" ")))
}

fn plant(fs: &Fs, root: &str) {
    let at = |name: &str| format!("{root}/{name}");
    fs.create_dir_all(at("checkout/deps/one"), 0o755).unwrap();
    fs.create_dir_all(at("checkout/.git"), 0o755).unwrap();
    fs.symlink("deps", at("checkout/linked")).unwrap();
    for (name, content) in [
        ("source", "same"),
        ("checkout/copied", "same"),
        ("checkout/changed", "other"),
    ] {
        fs.write(at(name), content, 0o644).unwrap();
    }
}

fn rebuildable(fs: &Fs, root: &str, question: &str) -> String {
    let claim: Claim = read(&question.replace("ROOT", root));
    let pinned = pin_rebuildable(fs, &format!("{root}/checkout"), &[claim]);
    let pinned = pinned.map(|pinned| format!("{} {}", pinned[0].path, pinned[0].sha256));
    told(pinned).replace(root, "ROOT")
}

#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
fn plugins_are_read_as_go_reads_them() {
    let mut go: BTreeMap<String, Answers> =
        serde_json::from_str(include_str!("../../testdata/plugins.json")).unwrap();
    let mut agrees = |name: &str, answer: &dyn Fn(&str) -> String| {
        for (question, want) in go.remove(name).unwrap() {
            assert_eq!(answer(&question), want, "{name} of {question:?}");
        }
    };
    agrees("first_frame", &frame);
    agrees("surfaces", &surfaces);
    agrees("agent", &normalize_agent);
    agrees("capabilities", &|question| {
        let asked: Option<BTreeMap<String, Option<bool>>> = read(question);
        told(valid_capabilities(&asked.unwrap_or_default()).map(go_map))
    });
    agrees("skill_dirs", &skills_folder);
    agrees("log_value", &|question| log_value(&question.repeat(100)));
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().to_str().unwrap();
    files::here(|fs| {
        plant(fs, root);
        agrees("rebuildable", &|question| rebuildable(fs, root, question));
    });
    assert!(go.is_empty(), "not asked of the Rust: {:?}", go.keys());
}
