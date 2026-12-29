//! What manifests, values and store operations give, against recorded answers.
#![allow(clippy::disallowed_methods)]

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use attn_markdown::json::Value as Kept;
use attn_modules::modules::{
    self, Change, Copy, Error, Event, Files, Maker, MakerKind, Manifest, Module, Problem, Store,
    Taken, Tree,
};
use attn_rt::files::Fs;
use serde_json::{Map, Value, json};
use sha2::Digest as _;

fn manifest_dir() -> String {
    std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| env!("CARGO_MANIFEST_DIR").to_string())
}

fn values(name: &str) -> Value {
    let path = format!("{}/testdata/{name}", manifest_dir());
    attn_rt::files::here(|fs| {
        serde_json::from_slice(&fs.read(&path).expect("the values Go printed")).expect("JSON")
    })
}

fn kept(value: &Kept) -> Value {
    serde_json::from_str(&value.to_string()).expect("a kept value is JSON")
}

fn problems(problems: &[Problem]) -> Value {
    serde_json::to_value(problems).expect("problems are JSON")
}

fn refusal(result: &Result<impl Sized, Error>) -> Value {
    match result {
        Ok(_) => Value::Null,
        Err(Error::Refused(refused)) => json!({
            "code": refused.code, "message": refused.message, "problems": problems(&refused.problems),
        }),
        Err(err) => json!({ "error": err.to_string() }),
    }
}

fn dump(manifest: &Manifest) -> Value {
    let screens: Vec<_> = manifest
        .screens
        .iter()
        .map(|s| {
            json!({
                "name": s.name, "title": s.title, "script": s.script, "surface": s.surface,
                "place": s.place.text(), "at": s.at.map_or("", |at| at.text()), "opens": s.opens,
            })
        })
        .collect();
    let data: Vec<_> = manifest
        .data
        .iter()
        .map(|d| {
            json!({
                "name": d.name, "saved": d.saved,
            })
        })
        .collect();
    let programs: Vec<_> = manifest
        .programs
        .iter()
        .map(|p| {
            json!({
                "name": p.name, "run": p.run, "when": p.when.map_or("", |when| when.text()),
                "every": u64::try_from(p.every.as_nanos()).expect("a duration"),
            })
        })
        .collect();
    let declared = |of: &Option<modules::Type>| of.as_ref().map(|of| kept(&of.declared()));
    let commands: Vec<_> = manifest
        .commands
        .iter()
        .map(|c| {
            json!({
                "name": c.name, "title": c.title, "read_only": c.read_only,
                "program": c.program, "args": declared(&c.args), "result": declared(&c.result),
            })
        })
        .collect();
    let events: Vec<_> = manifest
        .events
        .iter()
        .map(|e| json!({ "name": e.name, "value": declared(&e.value) }))
        .collect();
    let for_person: Vec<_> = manifest
        .commands_for_person()
        .iter()
        .map(|c| c.name.clone())
        .collect();
    json!({
        "name": manifest.name, "title": manifest.title, "screens": screens, "data": data,
        "programs": programs, "commands": commands, "events": events, "forPerson": for_person,
    })
}

fn text(value: &Value) -> &str {
    value.as_str().expect("text")
}

fn each(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().expect("a list").iter()
}

#[track_caller]
fn same(ours: &Value, gos: &Value, of: &str) {
    assert!(ours == gos, "{of}\n  Rust: {ours}\n  Go:   {gos}");
}

fn files_of(manifest: &[u8]) -> Files {
    Files::from([
        ("module.toml".to_owned(), manifest.to_vec()),
        ("board.luau".to_owned(), b"return {}".to_vec()),
        ("b.lua".to_owned(), Vec::new()),
    ])
}

#[test]
fn manifests_are_read_or_refused_as_go_does() {
    let printed = values("manifests.json");
    let mut wrong = Vec::new();
    for case in each(&printed["cases"]) {
        let name = "board";
        let files = files_of(text(&case["manifest"]).as_bytes());
        let parsed = modules::parse_manifest(name, &files);
        let ours = match &parsed {
            Ok(manifest) => json!({ "read": dump(manifest) }),
            Err(_) => json!({ "refusal": refusal(&parsed) }),
        };
        let gos = match case.get("read") {
            Some(read) => json!({ "read": read }),
            None => json!({ "refusal": case["refusal"] }),
        };
        if ours != gos {
            wrong.push(format!(
                "{}\n  Rust: {ours}\n  Go:   {gos}",
                case["manifest"]
            ));
        }
    }
    for case in each(&printed["syntax"]) {
        let bytes: Vec<u8> = each(&case["manifest"])
            .map(|byte| {
                byte.as_u64()
                    .and_then(|byte| u8::try_from(byte).ok())
                    .expect("a byte")
            })
            .collect();
        let parsed = modules::parse_manifest(
            "board",
            &Files::from([("module.toml".to_owned(), bytes.clone())]),
        );
        let Err(Error::Refused(refused)) = &parsed else {
            panic!("{}: read", String::from_utf8_lossy(&bytes));
        };
        let ours = json!([refused.code, refused.problems[0].line]);
        let gos = json!([case["code"], case["line"]]);
        if ours != gos {
            wrong.push(format!(
                "{}\n  Rust: {ours}\n  Go:   {gos}",
                String::from_utf8_lossy(&bytes)
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

#[test]
fn data_that_names_a_place_is_refused() {
    let manifest =
        b"name = \"board\"\ntitle = \"Board\"\n[data.filter]\nin = \"window\"\nsaved = true\n";
    let Err(Error::Refused(refused)) = modules::parse_manifest("board", &files_of(manifest)) else {
        panic!("a module that names where its data is kept is read");
    };
    let told: Vec<_> = refused.problems.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(
        told,
        [r#"unknown key "in" in [data.filter] (valid: saved)"#]
    );
}

#[test]
fn a_manifest_that_nests_thousands_of_tables_is_read_as_go_does() {
    let printed = &values("manifests.json")["deep"];
    let manifest = text(&printed["manifest"]).as_bytes();
    let manifest = modules::parse_manifest("board", &files_of(manifest)).expect("a manifest");
    let copy = manifest.clone();
    assert!(copy == manifest);
    let value = copy.events[0].value.as_ref().expect("a value");
    let declared = value.declared().to_string();
    same(
        &json!(shortened(declared.as_bytes())),
        &printed["declared"],
        "the declared type",
    );
}

#[test]
fn a_version_is_heard_before_it_runs_and_not_when_its_script_is_refused() {
    let temp = tempfile::tempdir().expect("a folder");
    attn_rt::files::here(|fs| {
        let store = Store::new(temp.path().to_str().expect("a path"));
        let manifest = |saved: bool| {
            format!(
                "name = \"board\"\ntitle = \"Board\"\n[screen.main]\ntitle = \"Board\"\nscript = \"board.luau\"\nplace = \"tile\"\n[data.draft]\nsaved = {saved}\n"
            )
        };
        let files = Files::from([
            ("module.toml".to_owned(), manifest(false).into_bytes()),
            ("board.luau".to_owned(), b"return {}".to_vec()),
        ]);
        store.create(fs, "work", "board", files).expect("a module");
        let check = |dir: &str, manifest: &Manifest| check_bad(fs, dir, manifest);
        let take = || store.take(fs, "work", "board", Maker::default(), &check, UNIX_EPOCH);
        let (_, first) = take();
        first.expect("the first version runs");
        let heard = Arc::new(std::sync::Mutex::new(Vec::new()));
        let hears = heard.clone();
        store.set_before_run(Arc::new(move |_, _, to| {
            hears.lock().expect("a lock").push(to.data[0].saved);
            Ok(())
        }));
        let folder = store.folder("work", "board");
        let put = |name: &str, content: &str| {
            let path = format!("{folder}/{name}");
            fs.write(&path, content, 0o644).expect("a file");
        };
        put("module.toml", &manifest(true));
        put("board.luau", "BAD");
        let (_, refused) = take();
        assert_eq!(refusal(&refused)["code"], modules::codes::BAD_SCRIPT);
        assert_eq!(*heard.lock().expect("a lock"), Vec::<bool>::new());
        put("board.luau", "return {}");
        let (_, ran) = take();
        ran.expect("the next version runs");
        assert_eq!(*heard.lock().expect("a lock"), vec![true]);
    });
}

#[cfg(target_os = "linux")]
#[test]
fn a_file_whose_name_is_not_utf_8_is_never_left_out_unsaid() {
    use std::os::unix::ffi::OsStrExt;
    let temp = tempfile::tempdir().expect("a folder");
    attn_rt::files::here(|fs| {
        let store = Store::new(temp.path().to_str().expect("a path"));
        let manifest = b"name = \"board\"\ntitle = \"Board\"\n".to_vec();
        let files = Files::from([("module.toml".to_owned(), manifest)]);
        store.create(fs, "work", "board", files).expect("a module");
        let odd = std::path::Path::new(&store.folder("work", "board"))
            .join(std::ffi::OsStr::from_bytes(b"caf\xe9.csv"));
        fs.write(&odd, "kept", 0o644).expect("a file");
        let check = |_: &str, _: &Manifest| Ok(Vec::new());
        let by = Maker::default();
        let (taken, result) = store.take(fs, "work", "board", by, &check, UNIX_EPOCH);
        let Err(Error::Refused(refused)) = result else {
            panic!("taken: {taken:?}");
        };
        assert_eq!(refused.code, modules::codes::BAD_FOLDER);
        assert_eq!(refused.problems[0].file, "caf\u{fffd}.csv");
    });
}

#[test]
fn a_call_that_reads_no_folder_answers_while_the_store_is_held() {
    let temp = tempfile::tempdir().expect("a folder");
    let store = Store::new(temp.path().to_str().expect("a path"));
    let name = modules::built_ins()[0];
    let holds_first = Arc::new(AtomicBool::new(true));
    let (entered, release) = (Arc::new(Barrier::new(2)), Arc::new(Barrier::new(2)));
    let gate: modules::Gate = {
        let (entered, release) = (entered.clone(), release.clone());
        Arc::new(move || {
            if holds_first.swap(false, Ordering::SeqCst) {
                entered.wait();
                release.wait();
            }
            Ok(())
        })
    };
    store.set_built_in_gate(name, gate.clone());

    std::thread::scope(|threads| {
        let held = threads.spawn(|| attn_rt::files::here(|fs| store.get(fs, "work", name)));
        entered.wait();

        store.access(name).expect("the built-in module is on");
        store
            .built_in_refusal(name)
            .expect("the built-in module is on");
        store.set_built_in_gate(name, gate.clone());
        store.set_plugin_modules(BTreeMap::new());
        assert_eq!(store.problems("work", name), Vec::new());

        release.wait();
        held.join().expect("the held call").expect("the module");
    });
}

#[test]
fn every_built_in_module_is_embedded_whole_and_parses() {
    let folder = format!("{}/../../internal/modules/builtin", manifest_dir());
    attn_rt::files::here(|fs| {
        let listed = fs.read_dir(&folder).expect("the built-ins");
        let names: Vec<String> = listed
            .iter()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(modules::built_ins(), names);
        for name in names {
            let files = modules::shipped(&name).expect("a built-in");
            for (file, content) in &files {
                assert_eq!(
                    &fs.read(format!("{folder}/{name}/{file}")).expect(file),
                    content
                );
            }
            modules::parse_manifest(&name, &files).expect(&name);
        }
    });
}

#[test]
fn values_are_checked_against_types_as_go_does() {
    let printed = values("types.json");
    for case in each(&printed["cases"]) {
        let declared = text(&case["declared"]);
        let manifest =
            format!("name = \"board\"\ntitle = \"Board\"\n[event.e]\nvalue = {declared}\n");
        let manifest =
            modules::parse_manifest("board", &files_of(manifest.as_bytes())).expect(declared);
        let event = manifest.event_named("e").expect("the event");
        let wanted = event.value.as_ref().expect("a value");
        same(
            &refusal(&event.check_value(None)),
            &case["absent"],
            declared,
        );
        for check in each(&case["checks"]) {
            let value = text(&check["value"]);
            let of = format!("{declared} of {value}");
            same(
                &refusal(&event.check_value(Some(value.as_bytes()))),
                &check["event"],
                &of,
            );
            let checked = wanted.check_json("value", value.as_bytes());
            match check["checked"].get("error") {
                Some(_) => assert!(matches!(checked, Err(Error::Other(_))), "{of}"),
                None => same(&refusal(&checked), &check["checked"], &of),
            }
            if let Some(luau) = check["luau"].as_str() {
                let decoded = modules::decode_value(value.as_bytes()).expect(value);
                let with = wanted.with_luau_empty_lists(decoded).to_string();
                same(&json!(with), &json!(luau), &of);
            }
        }
    }
    let nothing = Event {
        name: "e".into(),
        value: None,
    };
    same(
        &refusal(&nothing.check_value(Some(b"1"))),
        &printed["undeclared"],
        "no value declared",
    );
}

#[test]
fn the_shared_cases_of_tree_apply_hold() {
    let path = format!(
        "{}/../../internal/modules/testdata/tree_apply.json",
        manifest_dir()
    );
    let printed: Value = attn_rt::files::here(|fs| {
        serde_json::from_slice(&fs.read(&path).expect("the cases")).expect("JSON")
    });
    for case in each(&printed) {
        let mut tree = Tree::default();
        for change in each(&case["changes"]) {
            let path: Vec<String> = each(&change["path"])
                .map(|part| text(part).to_owned())
                .collect();
            let value = change["value"]
                .as_str()
                .map(|value| modules::decode_value(value.as_bytes()).expect(value));
            let moved = tree.apply(Change { path, value });
            let after = Kept::Object(tree.0.clone()).to_string();
            same(
                &json!([moved, after]),
                &json!([change["moved"], change["after"]]),
                text(&case["name"]),
            );
        }
    }
}

#[test]
fn values_are_decoded_as_go_does() {
    for case in each(&values("values.json")) {
        let raw = text(&case["raw"]);
        match modules::decode_value(raw.as_bytes()) {
            Ok(value) => {
                let written = attn_rt::golang::compact_json(&value.to_string());
                same(&json!(written), &case["value"], raw);
            }
            Err(Error::Refused(refused)) => {
                let gos = text(&case["refused"]);
                match gos.split_once("the value is not JSON: ") {
                    Some(_) => assert!(
                        refused.message.starts_with("the value is not JSON: "),
                        "{raw}: {}",
                        refused.message
                    ),
                    None => same(&json!(refused.message), &case["refused"], raw),
                }
            }
            Err(err) => panic!("{raw}: {err}"),
        }
    }
}

fn shortened(content: &[u8]) -> String {
    match std::str::from_utf8(content) {
        Ok(text) if content.len() <= 300 => text.to_owned(),
        _ => {
            let sum: String = sha2::Sha256::digest(content)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            format!("{} bytes, sha256 {sum}", content.len())
        }
    }
}

fn summarize_built_ins(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(summarize_built_ins),
        Value::Object(fields) if fields.get("builtIn") == Some(&Value::Bool(true)) => {
            let versions = fields["versions"].as_array().map_or(0, Vec::len);
            fields.insert("versions".into(), json!(versions));
            fields.remove("storedBytes");
            fields.remove("plugin");
        }
        Value::Object(fields) => fields.values_mut().for_each(summarize_built_ins),
        _ => {}
    }
}

struct Run<'a> {
    fs: &'a Fs,
    root: String,
    store: Store,
    copy: Copy,
    now: SystemTime,
}

fn check_bad(fs: &Fs, dir: &str, manifest: &Manifest) -> Result<Vec<Problem>, Error> {
    let mut scripts = manifest.scripts();
    scripts.sort();
    let mut found = Vec::new();
    for script in scripts {
        let content = fs
            .read(format!("{dir}/{script}"))
            .map_err(|err| Error::Other(err.to_string()))?;
        if content.windows(3).any(|window| window == b"BAD") {
            found.push(Problem {
                file: script,
                line: 1,
                text: "it is bad".into(),
            });
        }
    }
    Ok(found)
}

fn module(m: &Module) -> Value {
    let versions: Vec<_> = m.versions.iter()
        .map(|v| json!({ "version": v.number, "hash": v.hash, "made_by": v.made_by, "not_run": v.not_run }))
        .collect();
    json!({
        "name": m.name, "builtIn": m.built_in, "plugin": m.plugin, "folder": m.folder, "running": m.running,
        "versions": versions, "storedBytes": m.stored_bytes, "changed": m.changed, "problems": problems(&m.problems),
    })
}

fn taken((taken, result): (Taken, Result<(), Error>)) -> Value {
    json!({
        "module": module(&taken.module), "ran": taken.ran, "made": taken.made,
        "problemsChanged": taken.problems_changed, "kept": taken.kept, "refusal": refusal(&result),
    })
}

impl Run<'_> {
    fn tree(&self, dir: &str) -> Value {
        use std::os::unix::fs::PermissionsExt;
        let mut files = Map::new();
        attn_rt::golang::filepath::walk_dir(self.fs, dir, &mut |at, kind| {
            if let Ok(kind) = kind
                && !kind.is_dir()
            {
                let mut name = at[dir.len() + 1..].to_owned();
                if self.fs.metadata(at).expect("a file").permissions().mode() & 0o111 != 0 {
                    name.push_str(" (executable)");
                }
                let content = self.fs.read(at).expect("a file");
                files.insert(name, json!(shortened(&content)));
            }
            Ok::<_, ()>(attn_rt::golang::filepath::Walk::On)
        })
        .expect("the walk");
        Value::Object(files)
    }

    fn read(&self, path: String) -> Value {
        json!(String::from_utf8_lossy(
            &self.fs.read(path).unwrap_or_default()
        ))
    }

    fn step(&mut self, step: &Value) -> Value {
        const PROFILE: &str = "work";
        let fs = self.fs;
        let name = step["name"].as_str().unwrap_or_default();
        let kind = text(&step["do"]);
        self.now += Duration::from_secs(1) + Duration::from_nanos(1500);
        let now = self.now;
        let folder = self.store.folder(PROFILE, name);
        let by = Maker {
            kind: MakerKind::Agent,
            session: "s-1".into(),
        };
        let check = |dir: &str, manifest: &Manifest| check_bad(fs, dir, manifest);
        let given = || {
            step["files"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(file, content)| (file.clone(), text(content).to_owned()))
        };
        let to = step["to"].as_i64();
        let value = step["value"].as_str().unwrap_or_default();
        let store = &self.store;
        let outcome = match kind {
            "create" => {
                let files = given()
                    .map(|(file, content)| (file, content.into_bytes()))
                    .collect();
                let made = store.create(fs, PROFILE, name, files);
                json!({ "module": module(&made.as_ref().cloned().unwrap_or_default()), "refusal": refusal(&made) })
            }
            "write" => {
                for (file, content) in given() {
                    let target = format!("{folder}/{}", file.trim_end_matches(" (executable)"));
                    let _ = fs.remove_file(&target);
                    if content.is_empty() {
                        continue;
                    }
                    let parent = attn_rt::golang::filepath::dir(&target);
                    attn_rt::golang::filepath::mkdir_all(fs, &parent, 0o755).expect("folders");
                    let mode = if file.ends_with(" (executable)") {
                        0o755
                    } else {
                        0o644
                    };
                    fs.write(&target, content, mode).expect("a file");
                }
                Value::Null
            }
            "plant" => {
                for (file, content) in given() {
                    let target = format!("{}/{PROFILE}/{file}", self.root);
                    let parent = attn_rt::golang::filepath::dir(&target);
                    attn_rt::golang::filepath::mkdir_all(fs, &parent, 0o755).expect("folders");
                    fs.write(&target, content, 0o644).expect("a file");
                }
                Value::Null
            }
            "stored" => {
                let kept = [
                    name.to_owned(),
                    format!(".next-{name}"),
                    format!(".last-{name}"),
                ];
                let versions = format!("{}/{PROFILE}/.versions", self.root);
                kept.into_iter()
                    .map(|kept| {
                        let held = self.tree(&format!("{versions}/{kept}"));
                        (kept, held)
                    })
                    .collect()
            }
            "take" => taken(store.take(fs, PROFILE, name, by, &check, now)),
            "undo" => taken(store.undo(fs, PROFILE, name, to, &check, now)),
            "pull" => {
                let pulled = store.pull(fs, PROFILE, name);
                if let Ok(copy) = &pulled {
                    self.copy = copy.clone();
                }
                let record = pulled.as_ref().ok().and_then(|copy| copy.pulled.clone());
                json!({ "pulled": record, "refusal": refusal(&pulled) })
            }
            "edit" => {
                for (file, content) in given() {
                    match content.is_empty() {
                        true => self.copy.files.remove(&file),
                        false => self.copy.files.insert(file, content.into_bytes()),
                    };
                }
                Value::Null
            }
            "push" => taken(store.push(fs, PROFILE, name, &self.copy, by, &check, now)),
            "pushFails" => {
                let (did, result) = store.push(fs, PROFILE, name, &self.copy, by, &check, now);
                let mut outcome = taken((did, Ok(())));
                outcome["refusal"] = json!(result.is_err());
                outcome
            }
            "remove" => refusal(&store.remove(fs, PROFILE, name)),
            "removeProfile" => refusal(&store.remove_profile(fs, PROFILE)),
            "setUp" => refusal(&store.set_up(fs, PROFILE, name, now)),
            "get" => {
                let got = store.get(fs, PROFILE, name);
                json!({ "module": module(&got.as_ref().cloned().unwrap_or_default()), "refusal": refusal(&got) })
            }
            "list" => {
                let listed = store.list(fs, PROFILE);
                let modules: Vec<_> = listed.iter().flatten().map(module).collect();
                json!({ "modules": modules, "refusal": refusal(&listed) })
            }
            "start" => {
                let source = store.running(fs, PROFILE, name);
                match &source {
                    Err(_) => refusal(&source),
                    Ok(source) => source.manifest.programs.iter()
                        .map(|program| {
                            let start = source.start_of(program);
                            let set = store.set_start(fs, PROFILE, name, &program.name, Some(start.clone()));
                            set.expect("a start");
                            json!({ "program": program.name, "hash": start.hash, "keeps": source.keeps(program, &start) })
                        })
                        .collect(),
                }
            }
            "stop" => refusal(&store.set_start(fs, PROFILE, name, value, None)),
            "starts" => {
                let starts = store.starts(fs, PROFILE, name);
                let held: BTreeMap<_, _> = starts.as_ref().cloned().unwrap_or_default();
                json!({ "starts": held, "refusal": refusal(&starts) })
            }
            "save" => {
                let mut tree = Tree::default();
                if value != "{}" {
                    tree.0.insert(
                        "cards".into(),
                        modules::decode_value(value.as_bytes()).expect(value),
                    );
                }
                refusal(&store.save(fs, PROFILE, name, &tree, &["cards".into()]))
            }
            "saveDeep" => {
                let mut tree = Tree::default();
                let mut path = vec!["cards".to_owned()];
                path.extend((0..to.expect("a depth")).map(|_| "a".to_owned()));
                tree.apply(Change::put(path, Kept::Bool(true)));
                refusal(&store.save(fs, PROFILE, name, &tree, &["cards".into()]))
            }
            "load" => {
                let source = store.running(fs, PROFILE, name);
                match &source {
                    Err(_) => refusal(&source),
                    Ok(source) => {
                        let loaded = store.load_saved(fs, PROFILE, &source.manifest);
                        let tree = loaded.as_ref().cloned().unwrap_or_default();
                        let tree = attn_rt::golang::compact_json(&Kept::Object(tree.0).to_string());
                        json!({ "tree": tree, "refusal": refusal(&loaded) })
                    }
                }
            }
            other => panic!("no step {other}"),
        };
        let mut expected = json!({ "outcome": outcome });
        if !name.is_empty() && !modules::built_in(name) {
            expected["folder"] = self.tree(&folder);
            expected["versions"] = self.read(format!(
                "{}/{PROFILE}/.versions/{name}/versions.json",
                self.root
            ));
            expected["starts"] =
                self.read(format!("{}/{PROFILE}/.programs/{name}.json", self.root));
            expected["data"] = self.tree(&self.store.data_folder(PROFILE, name));
        }
        let cleaned = expected.to_string().replace(&self.root, "<root>");
        let mut cleaned: Value = serde_json::from_str(&cleaned).expect("JSON");
        summarize_built_ins(&mut cleaned["outcome"]);
        cleaned
    }
}

#[test]
fn the_store_does_what_gos_does() {
    let printed = values("store.json");
    let temp = tempfile::tempdir().expect("a folder");
    let root = temp.path().to_str().expect("a path").to_owned();
    attn_rt::files::here(|fs| {
        let store = Store::new(&root);
        let manifest = "name = \"extra\"\ntitle = \"Extra\"\n[screen.a]\nscript = \"main.luau\"\nplace = \"tile\"\n";
        let files = [
            ("module.toml", manifest),
            ("main.luau", "return 1"),
            ("run.sh", "#!/bin/sh\n"),
        ];
        store.set_plugin_modules(BTreeMap::from([(
            "extra".to_owned(),
            modules::PluginModule {
                plugin: "maker".into(),
                files: files
                    .iter()
                    .map(|(name, content)| ((*name).to_owned(), content.as_bytes().to_vec()))
                    .collect(),
                executables: ["run.sh".to_owned()].into(),
            },
        )]));
        let mut run = Run {
            fs,
            store,
            root,
            copy: Copy::default(),
            now: UNIX_EPOCH + Duration::from_secs(1_798_099_200),
        };
        for (at, step) in each(&printed).enumerate() {
            let ours = run.step(step);
            let gos = &step["expected"];
            for part in ["outcome", "folder", "versions", "starts", "data"] {
                same(
                    &ours[part],
                    &gos[part],
                    &format!("step {at} {} {}: {part}", step["do"], step["name"]),
                );
            }
        }
    });
}

#[test]
fn module_api_target_syntax_and_range() {
    let files = |manifest: &str| {
        Files::from([
            ("module.toml".to_owned(), manifest.as_bytes().to_vec()),
            ("main.luau".to_owned(), b"return {}".to_vec()),
        ])
    };
    let head = "name = \"board\"\ntitle = \"Board\"\n[screen.a]\nscript = \"main.luau\"\nplace = \"tile\"\n";

    let omitted = modules::parse_manifest("board", &files(head)).expect("omitted api parses");
    assert_eq!(omitted.api, modules::BASELINE_API);
    assert_eq!(omitted.api_line, 0);

    let baseline = modules::parse_manifest("board", &files(&format!("api = 1\n{head}")))
        .expect("api = 1 parses");
    assert_eq!(baseline.api, 1);
    assert_eq!(baseline.api_line, 1);

    let newer = modules::parse_manifest(
        "board",
        &files("name = \"board\"\ntitle = \"Board\"\napi = 2\n[screen.a]\nscript = \"main.luau\"\nplace = \"tile\"\n"),
    )
    .expect("api = 2 parses syntactically");
    assert_eq!(newer.api, 2);
    assert_eq!(newer.api_line, 3);

    for (bad, want) in [
        ("api = 0\n", "api must be 1 or higher, not 0"),
        ("api = -1\n", "api must be 1 or higher, not -1"),
    ] {
        let err = modules::parse_manifest("board", &files(&format!("{bad}{head}")))
            .expect_err("non-positive api must fail");
        let refusal = err.refusal().expect("refusal");
        assert_eq!(refusal.code, modules::codes::BAD_MANIFEST);
        assert_eq!(refusal.problems[0].file, "module.toml");
        assert_eq!(refusal.problems[0].line, 1);
        assert_eq!(refusal.problems[0].text, want);
    }

    let wrong_type = modules::parse_manifest("board", &files(&format!("api = \"1\"\n{head}")))
        .expect_err("string api must fail");
    assert_eq!(
        wrong_type.refusal().expect("refusal").code,
        modules::codes::BAD_MANIFEST
    );

    assert_eq!(
        modules::ApiRange::new(1, 1).check(1),
        modules::ApiFit::Supported
    );
    assert_eq!(
        modules::ApiRange::new(1, 1).check(2),
        modules::ApiFit::TooNew
    );
    assert_eq!(
        modules::ApiRange::new(1, 2).check(1),
        modules::ApiFit::Supported
    );
    assert_eq!(
        modules::ApiRange::new(1, 2).check(2),
        modules::ApiFit::Supported
    );
    assert_eq!(
        modules::ApiRange::new(2, 4).check(1),
        modules::ApiFit::TooOld
    );
    assert_eq!(
        modules::ApiRange::new(2, 4).check(2),
        modules::ApiFit::Supported
    );
    assert_eq!(
        modules::ApiRange::new(2, 4).check(5),
        modules::ApiFit::TooNew
    );
}

#[test]
fn module_api_store_checks_additive_too_new_and_retired() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path().to_str().expect("path").to_owned();
    let now = UNIX_EPOCH + Duration::from_secs(1_798_099_200);
    let profile = "p1";
    let maker = Maker {
        kind: MakerKind::Person,
        session: String::new(),
    };
    let manifest_with = |api_line: &str| {
        format!(
            "name = \"notes\"\ntitle = \"Notes\"\n{api_line}[data.items]\nsaved = true\n[screen.a]\nscript = \"a.luau\"\nplace = \"tile\"\n"
        )
    };
    let copy_of = |api_line: &str, body: &str| Copy {
        files: Files::from([
            (
                "module.toml".to_owned(),
                manifest_with(api_line).into_bytes(),
            ),
            ("a.luau".to_owned(), body.as_bytes().to_vec()),
        ]),
        executables: Default::default(),
        pulled: None,
    };

    attn_rt::files::here(|fs| {
        let store1 = Store::with_supported_api(&root, modules::ApiRange::new(1, 1));
        let checked = AtomicBool::new(false);
        let check = |_: &str, _: &Manifest| {
            checked.store(true, Ordering::SeqCst);
            Ok(Vec::new())
        };

        let (pushed, res) = store1.push(
            fs,
            profile,
            "notes",
            &copy_of("", "return 1"),
            maker.clone(),
            &check,
            now,
        );
        res.expect("unmarked module accepted under 1..=1");
        assert_eq!(pushed.module.running, 1);
        assert!(checked.swap(false, Ordering::SeqCst));

        let mut tree = Tree::default();
        tree.0.insert(
            "items".into(),
            modules::decode_value(br#"{"kept":"yes"}"#).expect("json"),
        );
        let running = store1.running(fs, profile, "notes").expect("v1 runs");
        assert_eq!(running.manifest.api, 1);
        store1
            .save(fs, profile, "notes", &tree, &["items".into()])
            .expect("save data");

        let (_, res) = store1.push(
            fs,
            profile,
            "notes",
            &copy_of("api = 2\n", "broken syntax"),
            maker.clone(),
            &check,
            now,
        );
        let err = res.expect_err("api = 2 refused under 1..=1");
        let refusal = err.refusal().expect("refusal");
        assert_eq!(refusal.code, modules::codes::UNSUPPORTED_API);
        assert_eq!(
            refusal.problems[0].text,
            "Notes needs module API 2, but this attn supports 1: update attn on the home's machine."
        );
        assert!(
            !checked.load(Ordering::SeqCst),
            "checker must not run on rejected api"
        );
        assert_eq!(
            store1
                .running(fs, profile, "notes")
                .expect("v1 stays")
                .version,
            1
        );

        let folder = store1.folder(profile, "notes");
        fs.write(
            &format!("{folder}/module.toml"),
            manifest_with("api = 2\n").as_bytes(),
            0o644,
        )
        .expect("edit manifest");
        let (taken, res) = store1.take(fs, profile, "notes", maker.clone(), &check, now);
        assert!(!taken.ran);
        assert_eq!(
            res.expect_err("take refuses api = 2")
                .refusal()
                .expect("refusal")
                .code,
            modules::codes::UNSUPPORTED_API
        );
        assert!(
            !checked.load(Ordering::SeqCst),
            "checker must not run on take"
        );
        assert!(!store1.problems(profile, "notes").is_empty());
        assert_eq!(
            store1
                .running(fs, profile, "notes")
                .expect("v1 stays")
                .version,
            1
        );

        let store12 = Store::with_supported_api(&root, modules::ApiRange::new(1, 2));
        assert_eq!(
            store12
                .running(fs, profile, "notes")
                .expect("v1 still runs under 1..=2")
                .version,
            1
        );
        let (pushed2, res) = store12.push(
            fs,
            profile,
            "notes",
            &copy_of("api = 2\n", "return 2"),
            maker.clone(),
            &check,
            now,
        );
        res.expect("api = 2 accepted under 1..=2");
        assert_eq!(pushed2.kept, 2);
        assert_eq!(pushed2.module.running, 3);
        assert!(checked.swap(false, Ordering::SeqCst));

        let store24 = Store::with_supported_api(&root, modules::ApiRange::new(2, 4));
        assert_eq!(
            store24
                .running(fs, profile, "notes")
                .expect("v3 runs under 2..=4")
                .version,
            3
        );
        let (_, res) = store24.undo(fs, profile, "notes", Some(1), &check, now);
        assert_eq!(
            res.expect_err("undo to retired v1 refused")
                .refusal()
                .expect("refusal")
                .code,
            modules::codes::UNSUPPORTED_API
        );
        assert_eq!(
            store24
                .running(fs, profile, "notes")
                .expect("v3 stays after refused undo")
                .version,
            3
        );

        let (_, res) = store12.push(
            fs,
            profile,
            "legacy",
            &Copy {
                files: Files::from([
                    (
                        "module.toml".to_owned(),
                        "name = \"legacy\"\ntitle = \"Legacy\"\n[data.items]\nsaved = true\n[screen.a]\nscript = \"a.luau\"\nplace = \"tile\"\n"
                            .as_bytes()
                            .to_vec(),
                    ),
                    ("a.luau".to_owned(), b"return 1".to_vec()),
                ]),
                executables: Default::default(),
                pulled: None,
            },
            maker.clone(),
            &check,
            now,
        );
        res.expect("legacy v1 pushed under 1..=2");
        store12
            .save(fs, profile, "legacy", &tree, &["items".into()])
            .expect("save legacy data");

        let err = store24
            .running(fs, profile, "legacy")
            .expect_err("legacy v1 refused under 2..=4");
        let refusal = err.refusal().expect("refusal");
        assert_eq!(refusal.code, modules::codes::UNSUPPORTED_API);
        assert_eq!(
            refusal.problems[0].text,
            "Legacy needs module API 1 (no api line means 1), but this attn supports 2 to 4: update Legacy."
        );
        let active_names: Vec<String> = store24
            .sources(fs, profile)
            .expect("sources")
            .into_iter()
            .map(|s| s.name)
            .collect();
        assert!(active_names.contains(&"notes".to_owned()));
        assert!(!active_names.contains(&"legacy".to_owned()));

        let (_, res) = store24.push(
            fs,
            profile,
            "legacy",
            &Copy {
                files: Files::from([
                    (
                        "module.toml".to_owned(),
                        "name = \"legacy\"\ntitle = \"Legacy\"\napi = 2\n[data.items]\nsaved = true\n[screen.a]\nscript = \"a.luau\"\nplace = \"tile\"\n"
                            .as_bytes()
                            .to_vec(),
                    ),
                    ("a.luau".to_owned(), b"return 2".to_vec()),
                ]),
                executables: Default::default(),
                pulled: None,
            },
            maker.clone(),
            &check,
            now,
        );
        res.expect("legacy recovered at api = 2");
        let recovered = store24.running(fs, profile, "legacy").expect("legacy runs");
        let loaded = store24
            .load_saved(fs, profile, &recovered.manifest)
            .expect("load saved");
        assert_eq!(
            loaded.0.get("items").map(|v| v.to_string()).as_deref(),
            Some(r#"{"kept":"yes"}"#)
        );

        store24.set_plugin_modules(BTreeMap::from([(
            "plug".to_owned(),
            modules::PluginModule {
                plugin: "acme".into(),
                files: Files::from([
                    (
                        "module.toml".to_owned(),
                        "name = \"plug\"\ntitle = \"Plug\"\napi = 1\n[screen.a]\nscript = \"a.luau\"\nplace = \"tile\"\n"
                            .as_bytes()
                            .to_vec(),
                    ),
                    ("a.luau".to_owned(), b"return 1".to_vec()),
                ]),
                executables: Default::default(),
            },
        )]));
        let err = store24
            .running(fs, profile, "plug")
            .expect_err("retired plugin module refused");
        let refusal = err.refusal().expect("refusal");
        assert_eq!(refusal.code, modules::codes::UNSUPPORTED_API);
        assert_eq!(
            refusal.problems[0].text,
            "Plug needs module API 1, but this attn supports 2 to 4: update Plug."
        );
        assert!(
            !store24
                .sources(fs, profile)
                .expect("sources")
                .iter()
                .any(|s| s.name == "plug")
        );
    });
}
