//! What Go answers, printed by internal/rustvalues/catalog/catalog_test.go, and Go's own teaching corpus.

#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::collections::BTreeMap;
use std::fmt::Write;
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
use sha2::{Digest, Sha256};

static BUILTIN: LazyLock<Catalog> =
    LazyLock::new(|| catalog::builtin().expect("the built-in catalog loads"));

fn printed(text: &str) -> Value {
    serde_json::from_str(text).expect("Go prints JSON")
}

static BUILTIN_DIGESTS: LazyLock<Value> =
    LazyLock::new(|| printed(include_str!("../testdata/catalog_builtin.json")));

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

fn shape(section: &Value) -> Value {
    match section {
        Value::Object(entries) => entries
            .iter()
            .map(|(name, entry)| (name.clone(), Value::String(digest(entry))))
            .collect::<Map<_, _>>()
            .into(),
        Value::Array(items) if items.iter().all(Value::is_object) && !items.is_empty() => items
            .iter()
            .enumerate()
            .map(|(i, item)| {
                let label = item["name"].as_str().map_or(i.to_string(), str::to_string);
                json!(format!("{label} {}", digest(item)))
            })
            .collect::<Vec<_>>()
            .into(),
        other => json!(digest(other)),
    }
}

/// Compares an answer about the built-in catalog with the digests of Go's, which name the entry that differs.
fn answers(section: &str, ours: impl serde::Serialize) {
    let ours = serde_json::to_value(ours).expect("an answer is JSON");
    agree(section, shape(&ours), &BUILTIN_DIGESTS["answers"][section]);
}

#[test]
fn the_builtin_catalog_is_gos() {
    let ours = serde_json::to_value(&*BUILTIN).expect("a catalog is JSON");
    let ours: Map<String, Value> = entries(&ours)
        .iter()
        .map(|(name, section)| (name.clone(), shape(section)))
        .collect();
    agree("catalog", ours, &BUILTIN_DIGESTS["parsed"]);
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

fn spellings(command: &Command) -> Vec<String> {
    let head = format!("attn {}", command.name);
    let mut lines: Vec<String> = [
        "",
        " alpha",
        " alpha beta",
        " s-abc123 x",
        " x s-abc123",
        " <seed> \"two words\" <the rest of it>",
        " --json",
        " --nope",
        " [--json] <id>...",
        " 'unclosed",
        " <unclosed",
        " 12",
        " $(cat notes.md) -",
        " a b c d e < in.md",
    ]
    .map(|tail| format!("{head}{tail}"))
    .into();
    let mut everything = head.clone();
    for arg in &command.args {
        if ["pos", "rest", "words"].contains(&arg.cli.as_str()) {
            write!(everything, " <{}>", arg.name).unwrap();
            continue;
        }
        let cli = arg.cli.strip_suffix("...").unwrap_or(&arg.cli);
        let cli = if cli == "-m+" { "-m" } else { cli };
        if !cli.starts_with('-') {
            continue;
        }
        for flag in cli.split('|') {
            let one = format!("{head} {flag}");
            lines.extend([
                one.clone(),
                format!("{one} value"),
                format!("{one} 5"),
                format!("{one} $(cat f)"),
                format!("{one} - < notes.md"),
                format!("{one} -"),
                format!("{one} a b {flag} c"),
                format!("{head} first {flag} <value> last"),
            ]);
            write!(everything, " {flag} <{}>", arg.name).unwrap();
        }
    }
    let json = format!("{everything} --json");
    lines.extend([everything, json]);
    lines
}

#[test]
fn a_command_answers_as_in_go() {
    let c = &*BUILTIN;
    let ours: Vec<Value> = c
        .commands
        .iter()
        .map(|command| {
            let shared: Vec<Value> = command
                .args
                .iter()
                .filter_map(|arg| {
                    let (partner, prefix) = c.shared_positional(command, arg)?;
                    Some(json!([arg.name, partner, prefix]))
                })
                .collect();
            let mentions: Map<String, Value> = spellings(command)
                .into_iter()
                .map(|line| {
                    let mention = match c.tool_mention(&line) {
                        Ok(mention) => Value::String(mention),
                        Err(refused) => json!({"refused": refused}),
                    };
                    (line, mention)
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
    answers("commands", ours);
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
    answers("top_level", top_level);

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
    answers("families", families);

    let only = c.instruction_settings().into_iter().map(|setting| {
        let name = format!("only {setting}");
        (name, Some(setting))
    });
    let intents: BTreeMap<String, Value> = [("all".into(), None), ("none".into(), None)]
        .into_iter()
        .chain(only)
        .map(|(name, setting): (String, _)| {
            let on = |key: &str| name == "all" || setting.as_deref() == Some(key);
            let intent = json!({"map": c.intent_map(on), "instructions": c.instructions(on)});
            (name, intent)
        })
        .collect();
    answers("intents", intents);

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
    answers("rows", rows);
    let leads: Vec<String> = map.leads.iter().map(|lead| c.shell_lead(lead)).collect();
    answers("leads", leads);

    let gated = c.without_gated_args();
    let gated: Vec<String> = gated.commands.iter().map(|a| gated.signature(a)).collect();
    answers("without_gated_args", gated);
    answers("layer_families", c.layer_families());
    answers("tool_settings", c.tool_settings());
    answers("instruction_settings", c.instruction_settings());
    answers("do_description", c.do_description());
    answers("record_description", c.record_description());
    answers("read_description", c.read_description());
}

fn guide(commands: &[&Command], family: &str) -> String {
    let mut guide = format!(
        "## {family}\n\nRun `attn {family}`, `attn {family} --help` and `attn {family} <command> --help`.\n\n"
    );
    for command in commands {
        let spellings = spellings(command);
        let [.., everything, last] = spellings.as_slice() else {
            panic!("a command has its spellings");
        };
        let name = &command.name;
        let verb = name.strip_prefix(&format!("{family} ")).unwrap_or(name);
        writeln!(guide, "- `attn {name}`: one. `attn {name} --help` and `{everything}` or `{verb} x` then `say attn {name}`.").unwrap();
        writeln!(guide, "Read `{last}`, or `attn {name}|nothing`.").unwrap();
        for arg in command.args.iter().filter(|arg| arg.cli.starts_with('-')) {
            let flag = arg.cli.strip_suffix("...").unwrap_or(&arg.cli);
            let flag = flag.split('|').next().unwrap_or(flag).trim_end_matches('+');
            let value = &arg.name;
            writeln!(
                guide,
                "Pass `{flag}`, `{flag} <{value}>` or `{flag} value`."
            )
            .unwrap();
        }
        let indent = " ".repeat(everything.len());
        write!(guide, "\n    {everything}  does it with --json and attn {name} now\n      {indent} goes on: --nope, attn {name} x\n\n").unwrap();
        write!(guide, "```sh\nattn {name} \\\n  <id> \\\n  --json\n```\n").unwrap();
    }
    for flag in [
        "--json",
        "--session",
        "--profile",
        "--help",
        "--reason",
        "-m",
    ] {
        writeln!(guide, "Alone: `{flag}`.").unwrap();
    }
    guide
}

#[test]
fn a_guide_of_every_family_teaches_the_calls_go_teaches() {
    let c = &*BUILTIN;
    let families: BTreeMap<&str, Value> = c
        .top_level()
        .iter()
        .map(|top| {
            let guide = guide(&c.family_commands(top.name), top.name);
            let tool = c.teaching_tool_text(&guide);
            (top.name, json!({"guide": guide, "tool": tool}))
        })
        .collect();
    answers("family_teaching", families);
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
    let refusals = strings(&FIXED["refusals"]);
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
    answers("texts", digest(&ours));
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
    let builtin = SearchIndex::new(builtin_docs());
    let families = strings(&FIXED["families"]);
    let searches: BTreeMap<String, String> = strings(&FIXED["queries"])
        .into_iter()
        .map(|query| {
            let asked: Vec<Value> = families
                .iter()
                .map(|family| {
                    let options = SearchOptions {
                        query: query.clone(),
                        family: family.clone(),
                        limit: 25,
                        ..SearchOptions::default()
                    };
                    json!({"options": options})
                })
                .collect();
            let digest = digest(&hits(&builtin, &json!(asked)));
            (query, digest)
        })
        .collect();
    agree("search", searches, &BUILTIN_DIGESTS["search"]);
    let pages: Vec<Value> = items(&FIXED["page_options"])
        .iter()
        .map(|page| {
            let options = options(page);
            json!({"result": builtin.search(&options), "options": options})
        })
        .collect();
    agree("pages", digest(&pages), &BUILTIN_DIGESTS["pages"]);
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
    let tools: Vec<String> = BUILTIN
        .commands
        .iter()
        .filter(|command| command.is_tool())
        .map(Command::tool_name)
        .collect();
    let mut queries = strings(&FIXED["nearest_queries"]);
    for name in &tools {
        queries.extend([
            format!("{name}s"),
            name[..name.len() * 2 / 3].to_string(),
            name.replace('_', ""),
        ]);
    }
    let asked: Vec<Value> = queries.iter().map(|query| nearest(query, &tools)).collect();
    agree("nearest", digest(&asked), &BUILTIN_DIGESTS["nearest"]);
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
