//! What Go answers, printed by internal/rustvalues/catalog_test.go, and Go's own teaching corpus.

#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::LazyLock;

use attn_foundation::protocol::cli_text;
use attn_modules::catalog::{
    self, Catalog, Command, Effect, SearchArg, SearchDoc, SearchIndex, SearchOptions,
    nearest_names, receipt_of,
};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Map, Value, json};

static BUILTIN: LazyLock<Catalog> =
    LazyLock::new(|| catalog::builtin().expect("the built-in catalog loads"));

fn printed(text: &str) -> Value {
    serde_json::from_str(text).expect("Go prints JSON")
}

static ANSWERS: LazyLock<Value> =
    LazyLock::new(|| printed(include_str!("../testdata/catalog_answers.json")));

static SEARCH: LazyLock<Value> =
    LazyLock::new(|| printed(include_str!("../testdata/catalog_search.json")));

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

#[test]
fn the_builtin_catalog_is_gos() {
    let theirs = printed(include_str!("../testdata/catalog_builtin.json"));
    agree("catalog", &*BUILTIN, &theirs);
}

fn every(_: &str) -> bool {
    true
}

fn none(_: &str) -> bool {
    false
}

fn names(commands: &[&Command]) -> Vec<String> {
    commands
        .iter()
        .map(|command| command.name.clone())
        .collect()
}

#[test]
fn a_command_answers_as_in_go() {
    let c = &*BUILTIN;
    let theirs = items(&ANSWERS["commands"]);
    let ours: Vec<Value> = c
        .commands
        .iter()
        .zip(theirs)
        .map(|(command, theirs)| {
            let shared: Vec<Value> = command
                .args
                .iter()
                .filter_map(|arg| {
                    let (partner, prefix) = c.shared_positional(command, arg)?;
                    Some(json!([arg.name, partner, prefix]))
                })
                .collect();
            let mentions: Map<String, Value> = entries(&theirs["mentions"])
                .keys()
                .map(|line| {
                    let mention = match c.tool_mention(line) {
                        Ok(mention) => Value::String(mention),
                        Err(refused) => json!({"refused": refused}),
                    };
                    (line.clone(), mention)
                })
                .collect();
            json!({
                "name": command.name,
                "tool_name": command.tool_name(),
                "offered": command.is_offered(),
                "through_layer": command.through_layer(),
                "tool": command.is_tool(),
                "setting": c.setting(command),
                "signature": c.signature(command),
                "signature_with_none": c.signature(&command.with(none)),
                "shared_positional": shared,
                "mentions": mentions,
            })
        })
        .collect();
    assert_eq!(c.commands.len(), theirs.len());
    agree("commands", ours, &ANSWERS["commands"]);
}

#[test]
fn families_maps_and_descriptions_are_gos() {
    let c = &*BUILTIN;
    let top_level: Vec<Value> = c
        .top_level()
        .iter()
        .map(|top| {
            json!({
                "name": top.name,
                "summary": top.summary,
                "hidden": top.hidden,
                "file": top.file(),
                "map": top.map().is_some(),
            })
        })
        .collect();
    agree("top_level", top_level, &ANSWERS["top_level"]);

    let families: BTreeMap<&str, Value> = c
        .top_level()
        .iter()
        .map(|top| {
            let family = json!({
                "commands": names(&c.family_commands(top.name)),
                "group_commands": names(&c.group_commands(top.name)),
                "tools": names(&c.tools(top.name)),
                "offers": c.offers(top.name),
            });
            (top.name, family)
        })
        .collect();
    agree("families", families, &ANSWERS["families"]);

    let intents: BTreeMap<&str, Value> = entries(&ANSWERS["intents"])
        .keys()
        .map(|name| {
            let only = name.strip_prefix("only ");
            let on = |key: &str| name == "all" || only == Some(key);
            let intent = json!({"map": c.intent_map(on), "instructions": c.instructions(on)});
            (name.as_str(), intent)
        })
        .collect();
    assert_eq!(intents.len(), c.instruction_settings().len() + 2);
    agree("intents", intents, &ANSWERS["intents"]);

    let map = c.intent_map(every);
    let rows: Vec<Value> = map
        .rows
        .iter()
        .map(|row| {
            json!({
                "shell_only": row.shell_only(),
                "tool_line": row.tool_line(),
                "shell_line": c.shell_line(row),
            })
        })
        .collect();
    agree("rows", rows, &ANSWERS["rows"]);
    let leads: Vec<String> = map.leads.iter().map(|lead| c.shell_lead(lead)).collect();
    agree("leads", leads, &ANSWERS["leads"]);

    let gated = c.without_gated_args();
    let gated: Vec<String> = gated.commands.iter().map(|a| gated.signature(a)).collect();
    agree("without_gated_args", gated, &ANSWERS["without_gated_args"]);
    agree(
        "layer_families",
        c.layer_families(),
        &ANSWERS["layer_families"],
    );
    agree(
        "tool_settings",
        c.tool_settings(),
        &ANSWERS["tool_settings"],
    );
    let settings = c.instruction_settings();
    agree(
        "instruction_settings",
        settings,
        &ANSWERS["instruction_settings"],
    );
    agree(
        "do_description",
        c.do_description(),
        &ANSWERS["do_description"],
    );
    let record = c.record_description();
    agree("record_description", record, &ANSWERS["record_description"]);
}

#[test]
fn a_guide_of_every_family_teaches_the_calls_go_teaches() {
    let families = entries(&ANSWERS["family_teaching"]);
    assert_eq!(families.len(), BUILTIN.top_level().len());
    for (family, theirs) in families {
        let taught = BUILTIN.teaching_tool_text(text(&theirs["guide"]));
        agree(family, lines(&taught), &json!(lines(text(&theirs["tool"]))));
    }
}

fn lines(text: &str) -> Vec<&str> {
    text.split('\n').collect()
}

fn catalog_texts(c: &Catalog) -> Vec<&str> {
    let server = &c.server;
    let mut texts: Vec<&str> = vec![&server.name, &server.description, &server.intro];
    for script in [&server.act, &server.record] {
        texts.extend([script.title.as_str(), &script.text, &script.script]);
    }
    for group in &c.groups {
        texts.extend([group.summary.as_str(), &group.usage, &group.doc]);
        texts.extend(group.flags.iter().map(|flag| flag.doc.as_str()));
        for section in &group.sections {
            texts.extend([section.title.as_str(), &section.text]);
        }
        if let Some(reference) = &group.reference {
            texts.extend([reference.title.as_str(), &reference.intro]);
        }
        if let Some(map) = &group.map {
            texts.extend([map.lead.as_str(), &map.notes]);
        }
    }
    for command in &c.commands {
        texts.extend([command.summary.as_str(), &command.doc, &command.reason]);
        texts.extend([command.usage.as_str(), &command.returns, &command.picture]);
        texts.extend(command.args.iter().map(|arg| arg.doc.as_str()));
        texts.extend(command.errors.iter().map(|error| error.fix.as_str()));
    }
    texts.extend(c.types.values().map(|type_| type_.doc.as_str()));
    texts
}

#[test]
fn mentions_in_texts_and_refusals_read_as_in_go() {
    let c = &*BUILTIN;
    let refusals = strings(&ANSWERS["refusals"]);
    let mut ours = BTreeMap::new();
    for text in catalog_texts(c)
        .into_iter()
        .chain(refusals.iter().map(String::as_str))
    {
        let tool = c.tool_text(text);
        let taught = c.teaching_tool_text(text);
        let problems = c.mention_problems(text);
        let plain = c.plain_command(text).unwrap_or_default();
        let changed = tool != text
            || taught != text
            || !problems.is_empty()
            || !plain.is_empty()
            || cli_text(text) != text;
        if changed {
            let answer =
                json!({"tool": tool, "teaching": taught, "problems": problems, "plain": plain});
            ours.insert(text, answer);
        }
    }
    agree("texts", ours, &ANSWERS["texts"]);
}

#[test]
fn the_teaching_corpus_renders_as_it_says() {
    let corpus =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../internal/catalog/testdata/teaching");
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

fn builtin_docs() -> Vec<SearchDoc> {
    let c = &*BUILTIN;
    c.commands
        .iter()
        .filter(|command| command.is_tool())
        .map(|command| SearchDoc {
            name: command.tool_name(),
            family: command
                .name
                .split(' ')
                .next()
                .unwrap_or_default()
                .to_string(),
            effect: command.effect.clone(),
            signature: c.signature(command),
            summary: command.summary.clone(),
            description: command.doc.clone(),
            args: command
                .args
                .iter()
                .map(|arg| SearchArg {
                    name: arg.name.clone(),
                    type_name: arg.type_name.clone(),
                    required: arg.required,
                    values: arg.values.clone(),
                    doc: arg.doc.clone(),
                })
                .collect(),
        })
        .collect()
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
    let theirs = &SEARCH["search"];
    let builtin = SearchIndex::new(builtin_docs());
    agree(
        "builtin",
        hits(&builtin, &theirs["builtin"]),
        &theirs["builtin"],
    );
    let pages: Vec<Value> = items(&theirs["pages"])
        .iter()
        .map(|page| {
            let options = options(&page["options"]);
            json!({"result": builtin.search(&options), "options": options})
        })
        .collect();
    agree("pages", pages, &theirs["pages"]);
    let hand = SearchIndex::new(items(&theirs["hand_docs"]).iter().map(search_doc).collect());
    agree("hand", hits(&hand, &theirs["hand"]), &theirs["hand"]);
}

#[test]
fn the_nearest_names_are_gos() {
    let theirs = &SEARCH["nearest"];
    let tools = strings(&theirs["tools"]);
    for asked in items(&theirs["asked"]) {
        let query = text(&asked["query"]);
        let own = strings(&asked["names"]);
        let names = if own.is_empty() { &tools } else { &own };
        agree(query, nearest_names(query, names, 3), &asked["three"]);
        agree(query, nearest_names(query, names, 10), &asked["ten"]);
    }
}

#[test]
fn a_receipt_cuts_a_result_as_in_go() {
    for asked in items(&SEARCH["receipts"]) {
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

#[test]
fn a_catalog_is_read_and_refused_as_in_go() {
    let cases = printed(include_str!("../testdata/catalog_cases.json"));
    let mut found = Vec::new();
    for case in items(&cases) {
        let mut files: BTreeMap<&str, Vec<u8>> = entries(&case["files"])
            .iter()
            .map(|(name, content)| (name.as_str(), text(content).as_bytes().to_vec()))
            .collect();
        if let Some(bytes) = case["bytes"].as_object() {
            for (name, content) in bytes {
                let content = STANDARD.decode(text(content)).expect("base64");
                files.insert(name, content);
            }
        }
        let loaded = catalog::load(
            files
                .iter()
                .map(|(name, content)| (*name, content.as_slice())),
        );
        let name = text(&case["name"]);
        match (loaded, case["error"].as_str()) {
            (Ok(loaded), None) => {
                let ours = serde_json::to_value(loaded).expect("a catalog is JSON");
                differences(name, &ours, &case["catalog"], &mut found);
            }
            (Err(ours), Some(theirs)) if ours == theirs => {}
            (Err(ours), Some(theirs)) if both_refuse_the_bytes(&ours, theirs) => {}
            (Ok(_), Some(theirs)) => found.push(format!("{name}: Rust loads it, Go: {theirs:?}")),
            (Err(ours), theirs) => found.push(format!("{name}: Rust {ours:?}, Go {theirs:?}")),
        }
    }
    let count = found.len();
    found.truncate(60);
    assert!(count == 0, "{count} differences\n{}", found.join("\n"));
}
