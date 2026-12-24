//! Plays the scenes that internal/rustvalues printed from Go's store.
#![allow(clippy::disallowed_methods)]

mod play;

use play::{Rows, Seed, World};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
struct Values {
    scenes: Vec<Scene>,
}

#[derive(Deserialize)]
struct Scene {
    name: String,
    seeds: Option<Vec<Seed>>,
    calls: Vec<Call>,
    rows: Rows,
}

#[derive(Deserialize)]
struct Call {
    op: String,
    args: Vec<Value>,
    answer: Value,
    #[serde(default)]
    heard: Vec<Value>,
}

/// serde has its own words for text that is no JSON. What stands before them is the same.
fn alike(go: &Value, rust: &Value) -> bool {
    let error = |answer: &Value| Some(answer.get("error")?.as_str()?.to_string());
    match (error(go), error(rust)) {
        (Some(go), Some(rust)) => match go.split_once("invalid character") {
            Some((doing, _)) => rust.starts_with(doing),
            None => go == rust,
        },
        _ => *go == *rust,
    }
}

#[tokio::test]
async fn the_store_answers_as_go_does() {
    let groups = play::VALUES.map(|group| serde_json::from_str::<Values>(group).unwrap());
    let mut differences = Vec::new();
    for scene in groups.iter().flat_map(|group| &group.scenes) {
        let dir = tempfile::tempdir().unwrap();
        let mirror = play::new_folder(dir.path(), scene.seeds.as_deref().unwrap_or_default());
        let mut world = World::open(dir.path(), &mirror);
        for (n, call) in scene.calls.iter().enumerate() {
            let (answer, heard) = world.play(&call.op, &call.args).await;
            let asked = format!("{}, call {n}, {}", scene.name, call.op);
            if !alike(&play::same(call.answer.clone()), &answer) {
                differences.push(format!("{asked}\n  Go   {}\n  Rust {answer}", call.answer));
            }
            if heard != call.heard {
                let (go, rust) = (Value::from(call.heard.clone()), Value::from(heard));
                differences.push(format!("{asked} heard\n  Go   {go}\n  Rust {rust}"));
            }
        }
        world.close().await;
        let changed = world.changed();
        for table in scene.rows.keys().chain(changed.keys()) {
            let (go, rust) = (scene.rows.get(table), changed.get(table));
            let go = go.map(|rows| play::in_order(rows.iter().cloned().map(play::same).collect()));
            if go.as_ref() != rust {
                differences.push(format!(
                    "{}, rows of {table}\n  Go   {go:?}\n  Rust {rust:?}",
                    scene.name
                ));
            }
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}
