//! How the catalog is read, searched and rendered.

#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::PathBuf;
use std::sync::LazyLock;

use attn_modules::catalog::{
    self, Catalog, Effect, SearchArg, SearchDoc, SearchIndex, SearchOptions, nearest_names,
    receipt_of,
};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

static BUILTIN: LazyLock<Catalog> =
    LazyLock::new(|| catalog::builtin().expect("the built-in catalog loads"));

fn printed(text: &str) -> Value {
    serde_json::from_str(text).expect("Go prints JSON")
}

static FIXED: LazyLock<Value> =
    LazyLock::new(|| printed(include_str!("../testdata/catalog_fixed.json")));

fn text(value: &Value) -> &str {
    value.as_str().expect("a string")
}

fn items(value: &Value) -> &[Value] {
    value.as_array().expect("a list")
}

fn entries(value: &Value) -> &Map<String, Value> {
    value.as_object().expect("an object")
}

fn strings(value: &Value) -> Vec<String> {
    let items = value.as_array().map_or(&[][..], Vec::as_slice);
    items.iter().map(|item| text(item).to_string()).collect()
}

fn differences(at: &str, ours: &Value, theirs: &Value, found: &mut Vec<String>) {
    match (ours, theirs) {
        (Value::Object(a), Value::Object(b)) => {
            for key in a.keys().chain(b.keys().filter(|key| !a.contains_key(*key))) {
                let at = format!("{at}.{key}");
                match (a.get(key), b.get(key)) {
                    (Some(a), Some(b)) => differences(&at, a, b, found),
                    (a, b) => found.push(format!("{at}: Rust {a:?}, Go {b:?}")),
                }
            }
        }
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => {
            for (i, (a, b)) in a.iter().zip(b).enumerate() {
                differences(&format!("{at}[{i}]"), a, b, found);
            }
        }
        _ if ours == theirs => {}
        _ => found.push(format!("{at}: Rust {ours}, Go {theirs}")),
    }
}

fn agree(at: &str, ours: impl serde::Serialize, theirs: &Value) {
    let ours = serde_json::to_value(ours).expect("an answer is JSON");
    let mut found = Vec::new();
    differences(at, &ours, theirs, &mut found);
    let count = found.len();
    found.truncate(10);
    assert!(count == 0, "{count} differences\n{}", found.join("\n"));
}

fn canonical(out: &mut String, value: &Value) {
    match value {
        Value::Null => out.push('n'),
        Value::Bool(b) => write!(out, "{b};").unwrap(),
        Value::Number(n) => match (n.as_i64(), n.as_u64(), n.as_f64()) {
            (Some(n), ..) => write!(out, "#{n};").unwrap(),
            (None, Some(n), _) => write!(out, "#{n};").unwrap(),
            (None, None, float) => {
                let float = float.expect("a number JSON holds");
                write!(out, "f{:016x};", float.to_bits()).unwrap();
            }
        },
        Value::String(text) => write!(out, "s{}:{text}", text.len()).unwrap(),
        Value::Array(items) => {
            out.push('[');
            items.iter().for_each(|item| canonical(out, item));
            out.push(']');
        }
        Value::Object(entries) => {
            out.push('{');
            let mut names: Vec<&String> = entries.keys().collect();
            names.sort();
            for name in names {
                canonical(out, &Value::String(name.clone()));
                canonical(out, &entries[name]);
            }
            out.push('}');
        }
    }
}

fn digest(value: &impl serde::Serialize) -> String {
    let value = serde_json::to_value(value).expect("an answer is JSON");
    let mut text = String::new();
    canonical(&mut text, &value);
    let sum = Sha256::digest(text.as_bytes());
    sum[..8].iter().map(|byte| format!("{byte:02x}")).collect()
}

#[test]
fn the_teaching_corpus_renders_as_it_says() {
    let corpus = PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_else(|| env!("CARGO_MANIFEST_DIR").into()),
    )
    .join("../../internal/catalog/testdata/teaching");
    let mut rendered = 0;
    for entry in std::fs::read_dir(&corpus).expect("the corpus") {
        let path = entry.expect("the corpus").path();
        let name = path.to_string_lossy().into_owned();
        let Some(stem) = name
            .strip_suffix(".md")
            .filter(|stem| !stem.ends_with(".tool"))
        else {
            continue;
        };
        let written = std::fs::read_to_string(&path).expect("a guide");
        let want = std::fs::read_to_string(format!("{stem}.tool.md")).expect("its rendering");
        assert_eq!(BUILTIN.teaching_tool_text(&written), want, "{name}");
        rendered += 1;
    }
    assert!(rendered > 0, "the corpus is empty");
}

fn search_doc(printed: &Value) -> SearchDoc {
    let field = |name: &str| text(&printed[name]).to_string();
    let args = printed["args"].as_array().map_or(&[][..], Vec::as_slice);
    SearchDoc {
        name: field("name"),
        family: field("family"),
        effect: Effect(field("effect").into()),
        signature: field("signature"),
        summary: field("summary"),
        description: field("description"),
        args: args
            .iter()
            .map(|arg| SearchArg {
                name: text(&arg["name"]).to_string(),
                type_name: text(&arg["type"]).to_string(),
                required: arg["required"].as_bool().expect("a bool"),
                values: strings(&arg["values"]),
                doc: text(&arg["doc"]).to_string(),
            })
            .collect(),
    }
}

fn options(printed: &Value) -> SearchOptions {
    serde_json::from_value(printed.clone()).expect("options")
}

fn hits(index: &SearchIndex, theirs: &Value) -> Vec<Value> {
    items(theirs)
        .iter()
        .map(|asked| {
            let options = options(&asked["options"]);
            let result = index.search(&options);
            let hits: Vec<&str> = result.items.iter().map(|hit| hit.name.as_str()).collect();
            json!({
                "options": options,
                "hits": hits,
                "total": result.total,
                "remaining": result.remaining,
                "next": result.next,
            })
        })
        .collect()
}

#[test]
fn a_search_ranks_and_pages_as_in_go() {
    let hand = SearchIndex::new(items(&FIXED["hand_docs"]).iter().map(search_doc).collect());
    agree("hand", hits(&hand, &FIXED["hand"]), &FIXED["hand"]);
}

fn nearest(query: &str, names: &[String]) -> Value {
    json!({
        "query": query,
        "three": nearest_names(query, names, 3),
        "ten": nearest_names(query, names, 10),
    })
}

#[test]
fn the_nearest_names_are_gos() {
    let small = strings(&FIXED["small_names"]);
    let asked: Vec<Value> = items(&FIXED["small_nearest"])
        .iter()
        .map(|asked| nearest(text(&asked["query"]), &small))
        .collect();
    agree("small_nearest", asked, &FIXED["small_nearest"]);
}

#[test]
fn a_receipt_cuts_a_result_as_in_go() {
    for asked in items(&FIXED["receipts"]) {
        let receipt = receipt_of(&strings(&asked["paths"]));
        let result = printed(text(&asked["result"]));
        let ours = json!({
            "paths": asked["paths"],
            "names": receipt.names(),
            "whole": receipt.whole(),
            "receipt": receipt,
            "result": asked["result"],
            "cut": receipt.of(result.clone()),
            "list": receipt.of(json!([result, "x", null])),
        });
        agree(&asked["paths"].to_string(), ours, asked);
    }
}

#[test]
fn a_file_nested_past_the_limit_is_refused_and_overflows_nothing() {
    let server = b"server: {}\n".as_slice();
    for (depth, refusal) in [(200, "of 128"), (200_000, "of 10000")] {
        let types = format!(
            "types: {{a: {{json: {{b: {}{}}}}}}}\n",
            "[".repeat(depth),
            "]".repeat(depth)
        );
        let files = [("server.yaml", server), ("types.yaml", types.as_bytes())];
        let refused = catalog::load(files).expect_err("too deep");
        assert_eq!(
            refused,
            format!("types.yaml: yaml: exceeded max depth {refusal}")
        );
    }
}

/// yaml.v3 says which rule of UTF-8 a byte breaks; libyaml-safer only that one does.
fn both_refuse_the_bytes(ours: &str, theirs: &str) -> bool {
    ours == "other.yaml: yaml: invalid UTF-8" && theirs.ends_with("UTF-8 octet")
}

fn files_of(base: &Value, case: &Value) -> BTreeMap<String, Vec<u8>> {
    let mut files: BTreeMap<String, Vec<u8>> = entries(base)
        .iter()
        .map(|(name, content)| (name.clone(), text(content).as_bytes().to_vec()))
        .collect();
    for (name, change) in case["changes"].as_object().into_iter().flatten() {
        match change {
            Value::Null => {
                files.remove(name);
            }
            Value::String(content) => {
                files.insert(name.clone(), content.as_bytes().to_vec());
            }
            splice => {
                let at = |i: usize| splice[i].as_u64().expect("an index") as usize;
                let content = files.get_mut(name).expect("a base file");
                content.splice(at(0)..at(1), text(&splice[2]).bytes());
            }
        }
    }
    for (name, content) in case["bytes"].as_object().into_iter().flatten() {
        let content = STANDARD.decode(text(content)).expect("base64");
        files.insert(name.clone(), content);
    }
    files
}

fn load(files: &BTreeMap<String, Vec<u8>>) -> Result<Catalog, String> {
    catalog::load(
        files
            .iter()
            .map(|(name, content)| (name.as_str(), content.as_slice())),
    )
}

#[test]
fn a_catalog_is_read_and_refused_as_in_go() {
    let golden = printed(include_str!("../testdata/catalog_cases.json"));
    let mut found = Vec::new();
    for case in items(&golden["cases"]) {
        let name = text(&case["name"]);
        match (
            load(&files_of(&golden["base"], case)),
            case["error"].as_str(),
        ) {
            (Ok(loaded), None) => {
                let ours = digest(&loaded);
                if ours != text(&case["catalog"]) {
                    let loaded = serde_json::to_string(&loaded).expect("a catalog is JSON");
                    found.push(format!("{name}: Rust loads another catalog: {loaded}"));
                }
            }
            (Err(ours), Some(theirs)) if ours == theirs => {}
            (Err(ours), Some(theirs)) if both_refuse_the_bytes(&ours, theirs) => {}
            (Ok(_), Some(theirs)) => found.push(format!("{name}: Rust loads it, Go: {theirs:?}")),
            (Err(ours), theirs) => found.push(format!("{name}: Rust {ours:?}, Go {theirs:?}")),
        }
    }
    let count = found.len();
    found.truncate(20);
    assert!(count == 0, "{count} differences\n{}", found.join("\n"));
}

#[test]
fn a_tag_that_a_comma_follows_is_refused_and_stops_nothing() {
    let server = b"server: {}\n".as_slice();
    for types in [
        "types: {a: {json: {b: [!x, c]}}}\n",
        "types:\n  a:\n    json: {b: !x, c: d}\n",
        "types: {}\n...\n[!x, c]\n",
    ] {
        let files = [("server.yaml", server), ("types.yaml", types.as_bytes())];
        let refused = catalog::load(files).expect_err(types);
        assert!(refused.starts_with("types.yaml: yaml: "), "{refused}");
    }
}
