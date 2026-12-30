//! Plays recorded scenes on the store.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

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

/// What stands before Go's words for text that is no JSON, or no time, is the same.
fn alike(go: &Value, rust: &Value) -> bool {
    let error = |answer: &Value| Some(answer.get("error")?.as_str()?.to_string());
    match (error(go), error(rust)) {
        (Some(go), Some(rust)) => {
            let words = ["invalid character", "json: ", ": cannot parse"];
            match words.iter().find_map(|words| go.split_once(words)) {
                Some((doing, _)) => rust.starts_with(doing),
                None => go == rust,
            }
        }
        _ => same(go, rust),
    }
}

/// The last digits of a search score are those of each system's logarithm.
fn same(go: &Value, rust: &Value) -> bool {
    match (go, rust) {
        (Value::Number(go), Value::Number(rust)) if go.is_f64() && rust.is_f64() => {
            let (go, rust) = (go.as_f64().unwrap(), rust.as_f64().unwrap());
            (go - rust).abs() <= 1e-12 * go.abs()
        }
        (Value::Array(go), Value::Array(rust)) => {
            go.len() == rust.len() && go.iter().zip(rust).all(|(go, rust)| same(go, rust))
        }
        (Value::Object(go), Value::Object(rust)) => {
            go.len() == rust.len()
                && go
                    .iter()
                    .all(|(key, go)| rust.get(key).is_some_and(|rust| same(go, rust)))
        }
        _ => go == rust,
    }
}

#[test]
fn the_store_answers_as_go_does() {
    // SAFETY: this is the only test of the process, and no other thread runs yet.
    unsafe { std::env::set_var("TZ", play::ZONE) };
    let differences: Vec<String> = std::thread::scope(|threads| {
        let groups = play::VALUES.map(|group| threads.spawn(|| differences_in(group)));
        groups
            .into_iter()
            .flat_map(|group| group.join().unwrap())
            .collect()
    });
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

#[tokio::main(flavor = "current_thread")]
async fn differences_in(group: &str) -> Vec<String> {
    let mut differences = Vec::new();
    for scene in serde_json::from_str::<Values>(group).unwrap().scenes {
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
    differences
}
