//! What manifests, values and store operations give, against recorded answers.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier};
use std::time::{Duration, UNIX_EPOCH};

use attn_markdown::json::Value as Kept;
use attn_modules::modules::{
    self, Change, Copy, Error, Event, Files, Maker, MakerKind, Manifest, Origin, Problem, Store,
    Tree,
};
use attn_rt::files::Fs;
use serde_json::{Value, json};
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
                "program": c.program().unwrap_or_default(), "args": declared(&c.args), "result": declared(&c.result),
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
        [r#"unknown key "in" in [data.filter] (valid: saved, split, list)"#]
    );
}

const NOTES: &str = r#"name = "board"
title = "Board"
[screen.page]
script = "board.luau"
place = "tile"
[screen.bar]
script = "board.luau"
place = "title-bar"
[screen.csv]
script = "board.luau"
place = "tile"
opens = ["csv"]
[screen.drawn]
surface = "shown"
place = "tile"
[data.shown]
[data.plain]
[data.notes]
list = { title = "text", newest = "at" }
[program.worker]
run = ["./worker"]
when = "on-call"
"#;

#[test]
fn a_person_is_offered_commands_in_the_order_that_the_module_declares_them() {
    let opens = |name: &str| format!("[command.{name}]\ntitle = \"{name}\"\nscreen = \"page\"\n");
    let toml = format!("{NOTES}{}{}", opens("open"), opens("new"));
    let manifest = modules::parse_manifest("board", &files_of(toml.as_bytes()));
    let manifest = manifest.unwrap_or_else(|why| panic!("{why}"));
    let offered = manifest.commands_for_person().into_iter();
    let names: Vec<_> = offered.map(|command| command.name.as_str()).collect();
    assert_eq!(names, ["open", "new"]);
}

#[test]
fn a_command_that_the_palette_cannot_carry_out_is_refused_on_its_line() {
    let cases = [
        (
            "screen = \"page\"\ndata = \"notes\"",
            3,
            "command.go: set only one of program, screen, or data. Keep one and remove the others",
        ),
        (
            "screen = \"gone\"",
            2,
            "command.go: screen \"gone\" is not declared. Declare [screen.gone] or set screen to an existing screen",
        ),
        (
            "screen = \"bar\"",
            2,
            "command.go: screen \"bar\" has place = \"title-bar\" and does not open in a tile. Point screen at a tile or sidebar screen, or change place in [screen.bar]",
        ),
        (
            "screen = \"csv\"",
            2,
            "command.go: screen \"csv\" opens files and cannot be opened by a palette command. Point screen at a screen without opens, or remove opens from [screen.csv]",
        ),
        (
            "data = \"gone\"",
            2,
            "command.go: data \"gone\" is not declared. Declare [data.gone] or set data to one the module declares",
        ),
        (
            "data = \"shown\"",
            2,
            "command.go: data \"shown\" is a screen's surface and changes only through its program. Point data at a non-surface [data.<name>], or use program instead",
        ),
        (
            "data = \"notes\"\nargs = { at = \"string\" }",
            3,
            "command.go: args cannot declare \"at\" on a data command because attn sets \"at\" to the save time. Rename the argument",
        ),
        (
            "data = \"notes\"\nask = \"Write a note\"",
            3,
            "command.go: ask needs args with one \"string\" or \"data.<data>\" argument. Set args to one such argument, or remove ask",
        ),
        (
            "data = \"notes\"\nargs = { count = \"integer\" }\nask = \"How many\"",
            4,
            "command.go: ask needs args with one \"string\" or \"data.<data>\" argument. Set args to one such argument, or remove ask",
        ),
        (
            "data = \"notes\"\nask = \"Write a note\"\nargs = { text = \"string\", \"tag?\" = \"string\" }",
            3,
            "command.go: ask allows only one argument in args, but args has tag?, text. Keep a single \"string\" or \"data.<data>\" argument, or remove ask and open a screen",
        ),
        (
            "program = \"worker\"\nargs = { item = \"data.plain\" }",
            3,
            "command.go: args.item uses \"data.plain\", but [data.plain] has no list. Add list = { title = \"<field>\" } to [data.plain]",
        ),
        (
            "screen = \"page\"\nask = \"Find a note\"\nargs = { note = \"data.notes\" }\nnew = \"go\"",
            5,
            "command.go: new \"go\" does not name a command of this module that asks for a \"string\" argument. Give [command.go] an ask prompt and a \"string\" argument, or remove new",
        ),
        (
            "screen = \"page\"\n[data.unnamed]\nlist = { newest = \"at\" }",
            4,
            "data.unnamed: list requires title. Set title to the item field that holds its display name, such as list = { title = \"name\" }",
        ),
    ];
    let above = i64::try_from(NOTES.lines().count()).unwrap();
    for (command, line, text) in cases {
        let manifest = format!("{NOTES}[command.go]\n{command}\n");
        let parsed = modules::parse_manifest("board", &files_of(manifest.as_bytes()));
        let Err(Error::Refused(refused)) = parsed else {
            panic!("read:\n{command}");
        };
        let line = above + line;
        assert_eq!(
            refused.message,
            format!("module.toml:{line}: {text}"),
            "{command}"
        );
    }
}

#[test]
fn only_an_argument_of_a_command_is_an_item_of_data() {
    let elsewhere = [
        "[command.go]\nprogram = \"worker\"\nresult = \"data.notes\"\n",
        "[command.go]\nprogram = \"worker\"\nargs = { items = [\"data.notes\"] }\n",
        "[event.went]\nvalue = \"data.notes\"\n",
    ];
    for declared in elsewhere {
        let manifest = format!("{NOTES}{declared}");
        let parsed = modules::parse_manifest("board", &files_of(manifest.as_bytes()));
        let Err(Error::Refused(refused)) = parsed else {
            panic!("read:\n{declared}");
        };
        assert!(
            refused.message.contains("\"data.notes\" is not a type"),
            "{}",
            refused.message
        );
    }
}

#[test]
fn data_that_is_split_and_not_saved_is_refused() {
    let manifest = b"name = \"board\"\ntitle = \"Board\"\n[data.filter]\nsplit = true\n";
    let Err(Error::Refused(refused)) = modules::parse_manifest("board", &files_of(manifest)) else {
        panic!("a module that splits data which no file keeps is read");
    };
    let told: Vec<_> = refused.problems.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(told, ["data.filter: split = true needs saved = true"]);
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
        let copy = |saved: bool, script: &str| Copy {
            files: Files::from([
                ("module.toml".to_owned(), manifest(saved).into_bytes()),
                ("board.luau".to_owned(), script.as_bytes().to_vec()),
            ]),
            executables: Default::default(),
        };
        let origin = Origin::Folder {
            machine: "m1".into(),
            path: "/tmp/board".into(),
        };
        let check = |dir: &str, manifest: &Manifest| check_bad(fs, dir, manifest);
        let commit = |saved: bool, script: &str| {
            store.commit(
                fs,
                "work",
                "board",
                &copy(saved, script),
                origin.clone(),
                Maker::default(),
                &check,
                UNIX_EPOCH,
            )
        };
        commit(false, "return {}").expect("the first version runs");
        let heard = Arc::new(std::sync::Mutex::new(Vec::new()));
        let hears = heard.clone();
        store.set_before_run(Arc::new(move |_, _, to| {
            hears.lock().expect("a lock").push(to.data[0].saved);
            Ok(())
        }));
        let refused = commit(true, "BAD");
        assert_eq!(refusal(&refused)["code"], modules::codes::BAD_SCRIPT);
        assert_eq!(*heard.lock().expect("a lock"), Vec::<bool>::new());
        commit(true, "return {}").expect("the next version runs");
        assert_eq!(*heard.lock().expect("a lock"), vec![true]);
    });
}

#[cfg(target_os = "linux")]
#[test]
fn a_file_whose_name_is_not_utf_8_is_never_left_out_unsaid() {
    use std::os::unix::ffi::OsStrExt;
    let temp = tempfile::tempdir().expect("a folder");
    attn_rt::files::here(|fs| {
        let dir = temp.path().join("board");
        fs.create_dir_all(&dir, 0o755).expect("a folder");
        fs.write(
            dir.join("module.toml"),
            b"name = \"board\"\ntitle = \"Board\"\n",
            0o644,
        )
        .expect("a manifest");
        let odd = dir.join(std::ffi::OsStr::from_bytes(b"caf\xe9.csv"));
        fs.write(&odd, "kept", 0o644).expect("a file");
        let Err(Error::Refused(refused)) = modules::read_copy(fs, dir.to_str().expect("a path"))
        else {
            panic!("expected read_copy refusal");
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
            let moved = tree.apply(Change { path, value }).is_some();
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

#[test]
fn pure_store_commit_origin_export_undo_restore_remove_and_legacy_folder_preservation() {
    let temp = tempfile::tempdir().expect("a folder");
    let root = temp.path().to_str().expect("a path").to_owned();
    let now = UNIX_EPOCH + Duration::from_secs(1_798_099_200);
    let profile = "work";
    let by = Maker {
        kind: MakerKind::Agent,
        session: "s-1".into(),
    };
    let manifest = "name = \"board\"\ntitle = \"Board\"\n[screen.a]\nscript = \"main.luau\"\nplace = \"tile\"\n";
    let copy_of = |script: &str| Copy {
        files: Files::from([
            ("module.toml".to_owned(), manifest.as_bytes().to_vec()),
            ("main.luau".to_owned(), script.as_bytes().to_vec()),
        ]),
        executables: Default::default(),
    };
    let folder_a = Origin::Folder {
        machine: "m1".into(),
        path: "/work/board-a".into(),
    };
    let folder_b = Origin::Folder {
        machine: "m2".into(),
        path: "/work/board-b".into(),
    };
    let git_v1 = Origin::Git {
        url: "https://github.com/acme/board".into(),
        git_ref: "v1".into(),
        commit: "1111111111111111111111111111111111111111".into(),
    };

    attn_rt::files::here(|fs| {
        let store = Store::new(&root);
        let check = |dir: &str, manifest: &Manifest| check_bad(fs, dir, manifest);

        let legacy_dir = temp.path().join(profile).join("legacy-only");
        fs.create_dir_all(&legacy_dir, 0o755).expect("legacy dir");
        fs.write(legacy_dir.join("notes.txt"), "keep me", 0o644)
            .expect("legacy file");
        let listed = store.list(fs, profile).expect("list");
        assert!(!listed.iter().any(|m| m.name == "legacy-only"));

        let legacy_board = temp.path().join(profile).join("board");
        fs.create_dir_all(&legacy_board, 0o755)
            .expect("legacy board dir");
        fs.write(legacy_board.join("draft.txt"), "user edit", 0o644)
            .expect("legacy board file");

        store.can_create(fs, profile, "board").expect("can create");
        assert_eq!(
            refusal(&store.can_create(fs, profile, "sessions"))["code"],
            modules::codes::EXISTS
        );
        assert_eq!(
            refusal(&store.can_create(fs, profile, "attn"))["code"],
            modules::codes::BAD_NAME
        );

        let v1 = store
            .commit(
                fs,
                profile,
                "board",
                &copy_of("return 1"),
                folder_a.clone(),
                by.clone(),
                &check,
                now,
            )
            .expect("commit v1");
        assert!(v1.made && v1.ran);
        assert_eq!(v1.version, 1);
        assert_eq!(v1.previous_running, None);
        assert_eq!(v1.previous_origin, None);
        assert_eq!(v1.module.running_origin(), Some(&folder_a));
        assert_eq!(
            refusal(&store.can_create(fs, profile, "board"))["code"],
            modules::codes::EXISTS
        );

        let same = store
            .commit(
                fs,
                profile,
                "board",
                &copy_of("return 1"),
                folder_a.clone(),
                by.clone(),
                &check,
                now,
            )
            .expect("commit unchanged same origin");
        assert!(!same.made && !same.ran);
        assert_eq!(same.version, 1);

        let moved = store
            .commit(
                fs,
                profile,
                "board",
                &copy_of("return 1"),
                folder_b.clone(),
                by.clone(),
                &check,
                now,
            )
            .expect("commit identical files different origin");
        assert!(moved.made && moved.ran);
        assert_eq!(moved.version, 2);
        assert_eq!(moved.previous_running, Some(1));
        assert_eq!(moved.previous_origin, Some(folder_a.clone()));
        assert_eq!(moved.module.running_origin(), Some(&folder_b));

        assert_eq!(
            refusal(&store.restore(fs, profile, "board"))["code"],
            modules::codes::NOT_BUILT_IN
        );

        let mut exported = store
            .export_running(fs, profile, "board")
            .expect("export running");
        exported
            .files
            .insert("main.luau".into(), b"return 2".to_vec());
        let v3 = store
            .commit(
                fs,
                profile,
                "board",
                &exported,
                git_v1.clone(),
                by.clone(),
                &check,
                now,
            )
            .expect("commit git v3");
        assert!(v3.made && v3.ran);
        assert_eq!(v3.version, 3);
        assert_eq!(v3.origin, git_v1);
        assert_eq!(v3.previous_origin, Some(folder_b.clone()));

        let git_v1_new_commit = Origin::Git {
            url: "https://github.com/acme/board".into(),
            git_ref: "v1".into(),
            commit: "9999999999999999999999999999999999999999".into(),
        };
        let unchanged_git = store
            .commit(
                fs,
                profile,
                "board",
                &exported,
                git_v1_new_commit,
                by.clone(),
                &check,
                now,
            )
            .expect("commit same git files with newer commit");
        assert!(!unchanged_git.made && !unchanged_git.ran);
        assert_eq!(unchanged_git.version, 3);
        assert_eq!(unchanged_git.origin, git_v1);

        let v4 = store
            .commit(
                fs,
                profile,
                "board",
                &copy_of("return 3"),
                folder_b.clone(),
                by.clone(),
                &check,
                now,
            )
            .expect("commit forked folder v4");
        assert_eq!(v4.version, 4);

        let restored_git = store
            .restore(fs, profile, "board")
            .expect("restore forked git");
        assert!(restored_git.ran);
        assert_eq!(restored_git.module.running, 3);
        assert_eq!(restored_git.module.running_origin(), Some(&git_v1));

        let restored_again = store
            .restore(fs, profile, "board")
            .expect("restore git again");
        assert!(!restored_again.ran);
        assert_eq!(restored_again.module.running, 3);

        let undone = store.undo(fs, profile, "board", None).expect("undo to v4");
        assert!(undone.ran);
        assert_eq!(undone.module.running, 4);
        assert_eq!(undone.module.running_origin(), Some(&folder_b));
        let redone = store
            .undo(fs, profile, "board", Some(2))
            .expect("undo to v2");
        assert!(redone.ran);
        assert_eq!(redone.module.running, 2);
        let same_undo = store
            .undo(fs, profile, "board", Some(2))
            .expect("undo to already running");
        assert!(!same_undo.ran);

        let plugin_files = Files::from([
            (
                "module.toml".to_owned(),
                b"name = \"extra\"\ntitle = \"Extra\"\n[screen.a]\nscript = \"main.luau\"\nplace = \"tile\"\n"
                    .to_vec(),
            ),
            ("main.luau".to_owned(), b"return 1".to_vec()),
            ("run.sh".to_owned(), b"#!/bin/sh\n".to_vec()),
        ]);
        store.set_plugin_modules(BTreeMap::from([(
            "extra".to_owned(),
            modules::PluginModule {
                plugin: "maker".into(),
                files: plugin_files,
                executables: ["run.sh".to_owned()].into(),
            },
        )]));
        let p_copy = store
            .export_running(fs, profile, "extra")
            .expect("export plugin");
        assert!(p_copy.executables.contains("run.sh"));
        let p_v1 = store
            .commit(
                fs,
                profile,
                "extra",
                &p_copy,
                folder_a.clone(),
                by.clone(),
                &check,
                now,
            )
            .expect("commit unmodified plugin fork creates version 1 with folder origin");
        assert!(p_v1.made && p_v1.ran);
        assert_eq!(p_v1.version, 1);
        assert_eq!(p_v1.previous_running, Some(0));
        assert_eq!(p_v1.module.running_origin(), Some(&folder_a));
        let restored = store.restore(fs, profile, "extra").expect("restore plugin");
        assert!(restored.ran);
        assert_eq!(restored.module.running, 0);
        assert_eq!(restored.module.versions.len(), 1);

        let removed_origin = store.remove(fs, profile, "board").expect("remove board");
        assert_eq!(removed_origin, Some(folder_b));
        assert_eq!(
            fs.read(legacy_board.join("draft.txt"))
                .expect("legacy untouched"),
            b"user edit"
        );
        assert_eq!(
            fs.read(legacy_dir.join("notes.txt"))
                .expect("legacy-only untouched"),
            b"keep me"
        );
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
    };
    let origin = Origin::Folder {
        machine: "m1".into(),
        path: "/tmp/notes".into(),
    };

    attn_rt::files::here(|fs| {
        let store1 = Store::with_supported_api(&root, modules::ApiRange::new(1, 1));
        let checked = AtomicBool::new(false);
        let check = |_: &str, _: &Manifest| {
            checked.store(true, Ordering::SeqCst);
            Ok(Vec::new())
        };

        let committed = store1
            .commit(
                fs,
                profile,
                "notes",
                &copy_of("", "return 1"),
                origin.clone(),
                maker.clone(),
                &check,
                now,
            )
            .expect("unmarked module accepted under 1..=1");
        assert_eq!(committed.module.running, 1);
        assert!(checked.swap(false, Ordering::SeqCst));

        let mut tree = Tree::default();
        tree.0.insert(
            "items".into(),
            modules::decode_value(br#"{"kept":"yes"}"#).expect("json"),
        );
        let running = store1.running(fs, profile, "notes").expect("v1 runs");
        assert_eq!(running.manifest.api, 1);
        store1
            .save(
                fs,
                profile,
                &running.manifest,
                &tree,
                &[vec!["items".into()]],
            )
            .expect("save data");

        let err = store1
            .commit(
                fs,
                profile,
                "notes",
                &copy_of("api = 2\n", "broken syntax"),
                origin.clone(),
                maker.clone(),
                &check,
                now,
            )
            .expect_err("api = 2 refused under 1..=1");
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

        let store12 = Store::with_supported_api(&root, modules::ApiRange::new(1, 2));
        assert_eq!(
            store12
                .running(fs, profile, "notes")
                .expect("v1 still runs under 1..=2")
                .version,
            1
        );
        let committed2 = store12
            .commit(
                fs,
                profile,
                "notes",
                &copy_of("api = 2\n", "return 2"),
                origin.clone(),
                maker.clone(),
                &check,
                now,
            )
            .expect("api = 2 accepted under 1..=2");
        assert_eq!(committed2.module.running, 2);
        assert!(checked.swap(false, Ordering::SeqCst));

        let store24 = Store::with_supported_api(&root, modules::ApiRange::new(2, 4));
        assert_eq!(
            store24
                .running(fs, profile, "notes")
                .expect("v2 runs under 2..=4")
                .version,
            2
        );
        let res = store24.undo(fs, profile, "notes", Some(1));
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
                .expect("v2 stays after refused undo")
                .version,
            2
        );

        store12
            .commit(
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
                },
                origin.clone(),
                maker.clone(),
                &check,
                now,
            )
            .expect("legacy v1 committed under 1..=2");
        store12
            .save(
                fs,
                profile,
                &modules::Manifest {
                    name: "legacy".into(),
                    ..running.manifest.clone()
                },
                &tree,
                &[vec!["items".into()]],
            )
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

        store24
            .commit(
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
                },
                origin,
                maker.clone(),
                &check,
                now,
            )
            .expect("legacy recovered at api = 2");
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

#[test]
fn program_hash_counts_luau_files_only_when_module_runs_luau() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().to_string_lossy().into_owned();
    let maker = Maker {
        kind: MakerKind::Person,
        session: String::new(),
    };
    let check = |_: &str, _: &Manifest| Ok(Vec::new());
    let now = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let cases = [
        ("non-luau", r#"["./run"]"#, "#!/bin/sh\necho ok\n", false),
        (
            "wrapper-mentions-luau",
            r#"["./run"]"#,
            "#!/bin/sh\nluau helper.luau\n",
            true,
        ),
        ("run-invokes-luau", r#"["luau", "helper.luau"]"#, "", true),
    ];
    attn_rt::files::here(|fs| {
        let store = Store::new(&root);
        for (name, run_cmd, runner_body, should_change) in cases {
            let manifest = format!(
                "name = \"{name}\"\ntitle = \"T\"\n[screen.a]\nscript = \"a.luau\"\nplace = \"tile\"\n[program.p]\nrun = {run_cmd}\nwhen = \"always\"\n"
            );
            let mut files = Files::from([
                ("module.toml".to_owned(), manifest.into_bytes()),
                (
                    "a.luau".to_owned(),
                    b"return { render = function() end }\n".to_vec(),
                ),
                ("helper.luau".to_owned(), b"return 1\n".to_vec()),
            ]);
            if !runner_body.is_empty() {
                files.insert("run".to_owned(), runner_body.as_bytes().to_vec());
            }
            let origin = Origin::Folder {
                machine: "m1".into(),
                path: format!("/tmp/{name}"),
            };
            let copy = Copy {
                files: files.clone(),
                executables: Default::default(),
            };
            store
                .commit(
                    fs,
                    "p1",
                    name,
                    &copy,
                    origin.clone(),
                    maker.clone(),
                    &check,
                    now,
                )
                .expect("commit v1");
            let v1 = store.running(fs, "p1", name).expect("v1");
            let h1 = v1.program_hash(&v1.manifest.programs[0]);

            files.insert("helper.luau".to_owned(), b"return 2\n".to_vec());
            store
                .commit(
                    fs,
                    "p1",
                    name,
                    &Copy {
                        files,
                        executables: Default::default(),
                    },
                    origin,
                    maker.clone(),
                    &check,
                    now,
                )
                .expect("commit v2");
            let v2 = store.running(fs, "p1", name).expect("v2");
            let h2 = v2.program_hash(&v2.manifest.programs[0]);
            assert_eq!(h1 != h2, should_change, "case {name}");
        }
    });
}

#[test]
fn versions_deduplicate_shared_files_report_stored_bytes_and_repair_truncated_blobs() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().to_string_lossy().into_owned();
    let maker = Maker {
        kind: MakerKind::Person,
        session: String::new(),
    };
    let check = |_: &str, _: &Manifest| Ok(Vec::new());
    let now = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let manifest = b"name = \"dedup\"\ntitle = \"Dedup\"\n".to_vec();
    let shared = vec![b'a'; 1024];
    let first_only = b"one".to_vec();
    let second_only = b"two!".to_vec();

    attn_rt::files::here(|fs| {
        let store = Store::new(&root);
        let origin = Origin::Folder {
            machine: "m1".into(),
            path: "/tmp/dedup".into(),
        };
        let p1 = store
            .commit(
                fs,
                "p1",
                "dedup",
                &Copy {
                    files: Files::from([
                        ("module.toml".to_owned(), manifest.clone()),
                        ("shared.txt".to_owned(), shared.clone()),
                        ("note.txt".to_owned(), first_only.clone()),
                    ]),
                    executables: Default::default(),
                },
                origin.clone(),
                maker.clone(),
                &check,
                now,
            )
            .expect("v1");
        let expected_v1 = (manifest.len() + shared.len() + first_only.len()) as i64;
        assert_eq!(p1.module.stored_bytes, expected_v1);

        let shared_hash: String = sha2::Sha256::digest(&shared)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let blob_path = dir
            .path()
            .join("p1/.versions/dedup/files")
            .join(&shared_hash);
        std::fs::write(&blob_path, b"").expect("truncate blob");

        let p2 = store
            .commit(
                fs,
                "p1",
                "dedup",
                &Copy {
                    files: Files::from([
                        ("module.toml".to_owned(), manifest.clone()),
                        ("shared.txt".to_owned(), shared.clone()),
                        ("note.txt".to_owned(), second_only.clone()),
                    ]),
                    executables: Default::default(),
                },
                origin,
                maker.clone(),
                &check,
                now,
            )
            .expect("v2");
        assert_eq!(
            p2.module.stored_bytes,
            expected_v1 + second_only.len() as i64
        );
        assert_eq!(std::fs::read(&blob_path).expect("repaired blob"), shared);
    });
}

#[test]
fn run_folder_preserves_and_clears_executable_modes_across_commit_and_undo() {
    use std::os::unix::fs::PermissionsExt as _;

    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().to_string_lossy().into_owned();
    let maker = Maker {
        kind: MakerKind::Person,
        session: String::new(),
    };
    let check = |_: &str, _: &Manifest| Ok(Vec::new());
    let now = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let manifest = b"name = \"execs\"\ntitle = \"Execs\"\n".to_vec();
    let script = b"#!/bin/sh\necho hi\n".to_vec();

    attn_rt::files::here(|fs| {
        let store = Store::new(&root);
        let origin = Origin::Folder {
            machine: "m1".into(),
            path: "/tmp/execs".into(),
        };
        store
            .commit(
                fs,
                "p1",
                "execs",
                &Copy {
                    files: Files::from([
                        ("module.toml".to_owned(), manifest.clone()),
                        ("tool".to_owned(), script.clone()),
                    ]),
                    executables: std::collections::BTreeSet::from(["tool".to_owned()]),
                },
                origin.clone(),
                maker.clone(),
                &check,
                now,
            )
            .expect("v1");
        let src1 = store.running(fs, "p1", "execs").expect("running v1");
        let run1 = store
            .run_folder(fs, "p1", "prog", &src1)
            .expect("run folder v1");
        let mode1 = std::fs::metadata(std::path::Path::new(&run1).join("tool"))
            .unwrap()
            .permissions()
            .mode();
        assert_ne!(mode1 & 0o111, 0, "v1 tool must be executable");

        store
            .commit(
                fs,
                "p1",
                "execs",
                &Copy {
                    files: Files::from([
                        ("module.toml".to_owned(), manifest),
                        ("tool".to_owned(), script),
                    ]),
                    executables: Default::default(),
                },
                origin,
                maker,
                &check,
                now,
            )
            .expect("v2");
        let src2 = store.running(fs, "p1", "execs").expect("running v2");
        let run2 = store
            .run_folder(fs, "p1", "prog", &src2)
            .expect("run folder v2");
        let mode2 = std::fs::metadata(std::path::Path::new(&run2).join("tool"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode2 & 0o111, 0, "v2 tool must clear executable bit");

        store.undo(fs, "p1", "execs", None).expect("undo to v1");
        let src3 = store.running(fs, "p1", "execs").expect("running v1 again");
        let run3 = store
            .run_folder(fs, "p1", "prog", &src3)
            .expect("run folder after undo");
        let mode3 = std::fs::metadata(std::path::Path::new(&run3).join("tool"))
            .unwrap()
            .permissions()
            .mode();
        assert_ne!(mode3 & 0o111, 0, "undo must restore executable bit");
    });
}

#[test]
fn numbered_folder_history_migrates_running_version_and_keeps_started_programs() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().to_string_lossy().into_owned();
    let vroot = dir.path().join("p1/.versions/old");
    std::fs::create_dir_all(vroot.join("2")).unwrap();
    let manifest =
        "name = \"old\"\ntitle = \"Old\"\n[program.p]\nrun = [\"./p\"]\nwhen = \"always\"\n";
    std::fs::write(vroot.join("2/module.toml"), manifest).unwrap();
    std::fs::write(vroot.join("2/p"), "#!/bin/sh\n").unwrap();
    std::fs::write(
        vroot.join("versions.json"),
        r#"{"running":2,"versions":[{"version":1,"applied_at":"2026-01-01T00:00:00Z"},{"version":2,"applied_at":"2026-01-02T00:00:00Z"}]}"#,
    )
    .unwrap();
    std::fs::create_dir_all(dir.path().join("p1/.programs")).unwrap();
    std::fs::write(
        dir.path().join("p1/.programs/old.json"),
        r#"{"p":{"hash":"abc"}}"#,
    )
    .unwrap();

    attn_rt::files::here(|fs| {
        let store = Store::new(&root);
        let src = store.running(fs, "p1", "old").expect("migrated running");
        assert_eq!(src.version, 1);
        assert_eq!(src.manifest.title, "Old");
        let starts = store.starts(fs, "p1", "old").expect("started kept");
        assert!(starts.contains_key("p"));
    });
}

/// The saved data of one module, on a disk of its own.
struct Saved {
    folder: tempfile::TempDir,
    store: Store,
    tree: Tree,
}

const SPLIT: &str = "saved = true\nsplit = true";
const WHOLE: &str = "saved = true";

fn pages_kept(how: &str) -> Manifest {
    let manifest = format!("name = \"draw\"\ntitle = \"Board\"\n[data.pages]\n{how}\n");
    modules::parse_manifest("draw", &files_of_named(&manifest)).expect("a manifest")
}

fn files_of_named(manifest: &str) -> Files {
    Files::from([("module.toml".to_owned(), manifest.as_bytes().to_vec())])
}

impl Saved {
    fn new() -> Saved {
        let folder = tempfile::tempdir().expect("a folder");
        let store = Store::new(folder.path().to_str().expect("a path"));
        Saved {
            folder,
            store,
            tree: Tree::default(),
        }
    }

    fn change(&mut self, how: &str, path: &[&str], value: Option<Value>) -> Result<(), Error> {
        let path: Vec<String> = path.iter().map(|part| (*part).to_owned()).collect();
        let value = value.map(|value| {
            modules::decode_value(value.to_string().as_bytes()).expect("a value to keep")
        });
        let change = Change {
            path: path.clone(),
            value,
        };
        self.tree.apply(change).expect("a change");
        let manifest = pages_kept(how);
        attn_rt::files::here(|fs| (self.store).save(fs, "work", &manifest, &self.tree, &[path]))
    }

    fn read_again(&self, how: &str) -> Value {
        let manifest = pages_kept(how);
        let read = attn_rt::files::here(|fs| self.store.load_saved(fs, "work", &manifest));
        let read = read.expect("the saved data");
        read.0.get("pages").map_or(Value::Null, kept)
    }

    fn data(&self) -> std::path::PathBuf {
        self.folder.path().join("work/.data/draw")
    }

    /// Each file of the data and what it holds, by its path in the module's data folder.
    fn files(&self) -> BTreeMap<String, String> {
        let mut found = BTreeMap::new();
        let mut folders = vec![self.data()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).expect("a folder") {
                let path = entry.expect("an entry").path();
                if path.is_dir() {
                    folders.push(path);
                    continue;
                }
                let name = path.strip_prefix(self.data()).expect("a data file");
                let held = std::fs::read_to_string(&path).expect("text");
                found.insert(name.to_string_lossy().into_owned(), held);
            }
        }
        found
    }
}

#[test]
fn a_change_to_one_key_of_split_data_writes_only_that_keys_file() {
    let mut saved = Saved::new();
    for page in ["plan", "Plan", "../up", &"long ".repeat(80)] {
        let stroke = json!({"points": [0, 0.5]});
        saved
            .change(SPLIT, &["pages", page, "a"], Some(stroke))
            .unwrap();
    }
    let before = saved.files();
    assert_eq!(before.len(), 4, "{before:?}");
    let written = saved.data();
    let made = |name: &String| std::fs::metadata(written.join(name)).unwrap().ino();
    let first: BTreeMap<_, _> = before
        .keys()
        .map(|name| (name.clone(), made(name)))
        .collect();

    saved
        .change(SPLIT, &["pages", "Plan", "b"], Some(json!(1)))
        .unwrap();
    let after = saved.files();
    let differing: Vec<_> = (after.iter())
        .filter(|(name, _)| first[*name] != made(name))
        .map(|(_, held)| held.trim())
        .collect();
    assert_eq!(differing, [r#"{"Plan":{"a":{"points":[0,0.5]},"b":1}}"#]);
    assert_eq!(saved.read_again(SPLIT), kept(&saved.tree.0["pages"]));

    saved.change(SPLIT, &["pages", "../up"], None).unwrap();
    assert_eq!(saved.files().len(), 3);
    assert_eq!(saved.read_again(SPLIT), kept(&saved.tree.0["pages"]));
    saved.change(SPLIT, &["pages"], None).unwrap();
    assert_eq!(saved.files(), BTreeMap::new());
    assert_eq!(saved.read_again(SPLIT), Value::Null);
}

#[test]
fn split_data_reloads_an_empty_object_a_removal_and_a_non_object_as_saved() {
    let mut saved = Saved::new();
    saved.change(SPLIT, &["pages"], Some(json!({}))).unwrap();
    assert_eq!(saved.read_again(SPLIT), json!({}));
    assert_eq!(saved.read_again(WHOLE), json!({}));

    saved
        .change(SPLIT, &["pages", "plan", "a"], Some(json!(1)))
        .unwrap();
    saved.change(SPLIT, &["pages", "plan"], None).unwrap();
    assert_eq!(saved.read_again(SPLIT), json!({}));

    saved.change(SPLIT, &["pages"], None).unwrap();
    assert_eq!(saved.read_again(SPLIT), Value::Null);
    assert_eq!(saved.read_again(WHOLE), Value::Null);

    saved
        .change(SPLIT, &["pages", "plan"], Some(json!(1)))
        .unwrap();
    saved
        .change(SPLIT, &["pages"], Some(json!("note")))
        .unwrap();
    assert_eq!(saved.read_again(SPLIT), json!("note"));
    saved.change(SPLIT, &["pages"], None).unwrap();
    assert_eq!(saved.read_again(SPLIT), Value::Null);

    saved
        .change(WHOLE, &["pages"], Some(json!({"plan": 1})))
        .unwrap();
    saved.change(SPLIT, &["pages", "plan"], None).unwrap();
    assert_eq!(saved.read_again(SPLIT), json!({}));
}

#[test]
fn data_saved_whole_opens_split_and_whole_again_with_every_value() {
    let mut saved = Saved::new();
    let old = json!({"plan": {"a": 1}, "costs": {"b": 2}});
    saved.change(WHOLE, &["pages"], Some(old.clone())).unwrap();
    assert_eq!(saved.read_again(SPLIT), old);

    saved
        .change(SPLIT, &["pages", "plan", "c"], Some(json!(3)))
        .unwrap();
    let now = json!({"plan": {"a": 1, "c": 3}, "costs": {"b": 2}});
    assert_eq!(saved.files().len(), 2, "{:?}", saved.files());
    assert_eq!(saved.read_again(SPLIT), now);
    assert_eq!(saved.read_again(WHOLE), now);

    saved.change(WHOLE, &["pages", "costs"], None).unwrap();
    assert_eq!(Vec::from_iter(saved.files().into_keys()), ["pages.json"]);
    assert_eq!(saved.read_again(WHOLE), json!({"plan": {"a": 1, "c": 3}}));
}

#[test]
fn a_stop_while_data_is_being_split_loses_nothing_and_the_next_change_ends_it() {
    let mut saved = Saved::new();
    let old = json!({"plan": {"a": 1}, "costs": {"b": 2}, "old": {}});
    saved.change(WHOLE, &["pages"], Some(old)).unwrap();
    let whole = std::fs::read(saved.data().join("pages.json")).unwrap();
    saved
        .change(SPLIT, &["pages", "plan", "c"], Some(json!(3)))
        .unwrap();
    let costs = (saved.files().into_iter()).find(|(_, held)| held.contains("costs"));
    std::fs::remove_file(saved.data().join(costs.expect("a file").0)).unwrap();
    std::fs::write(saved.data().join("pages.json"), whole).unwrap();

    let now = json!({"plan": {"a": 1, "c": 3}, "costs": {"b": 2}, "old": {}});
    assert_eq!(saved.read_again(SPLIT), now);
    saved.change(SPLIT, &["pages", "old"], None).unwrap();
    assert_eq!(saved.files().len(), 2, "{:?}", saved.files());
    let now = json!({"plan": {"a": 1, "c": 3}, "costs": {"b": 2}});
    assert_eq!(saved.read_again(SPLIT), now);
}

#[test]
fn a_change_of_two_keys_that_cannot_be_saved_leaves_both_as_they_were() {
    let mut saved = Saved::new();
    saved
        .change(SPLIT, &["pages", "plan"], Some(json!(1)))
        .unwrap();
    saved
        .change(SPLIT, &["pages", "costs"], Some(json!(1)))
        .unwrap();
    let before = saved.files();
    let path = |held: &str| {
        let found = before.iter().find(|(_, content)| content.contains(held));
        saved.data().join(found.expect("a file").0)
    };
    let last = path("plan");
    std::fs::remove_file(&last).unwrap();
    std::fs::create_dir_all(last.join("in-the-way")).unwrap();

    let mut tree = saved.tree.clone();
    let mut back = Vec::new();
    for page in ["plan", "costs"] {
        let path = vec!["pages".to_owned(), page.to_owned(), "deep".to_owned()];
        let two = modules::decode_value(b"2").unwrap();
        back.extend(tree.apply(Change::put(path, two)));
    }
    let paths = Vec::from_iter(["plan", "costs"].map(|page| vec!["pages".into(), page.into()]));
    let manifest = pages_kept(SPLIT);
    let kept = attn_rt::files::here(|fs| saved.store.save(fs, "work", &manifest, &tree, &paths));
    assert!(matches!(kept, Err(Error::NotSaved(_))));
    for undoes in back.into_iter().rev() {
        tree.take_back(undoes);
    }
    assert!(tree == saved.tree);
    std::fs::remove_dir_all(&last).unwrap();
    for (name, held) in saved.files() {
        assert_eq!(before.get(&name), Some(&held));
    }
}

#[test]
fn file_and_folder_declare_in_args_result_event_and_screen_subject() {
    let manifest = br#"
name = "board"
title = "Board"

[screen.viewer]
script = "board.luau"
place = "tile"
opens = ["mp4"]

[screen.explicit]
script = "board.luau"
place = "tile"
opens = ["csv"]
subject = "file"

[screen.browser]
script = "board.luau"
place = "tile"
subject = "folder"

[screen.pair]
script = "board.luau"
place = "tile"
subject = { left = "file", "right?" = "file", items = [{ dir = "folder" }] }

[program.worker]
run = ["./worker.sh"]
when = "on-call"

[command.compare]
program = "worker"
args = { left = "file", right = "file", "dirs?" = ["folder"] }
result = { clip = "file", "parent?" = "folder" }

[event.selected]
value = { "file?" = "file", "folder?" = "folder" }
"#;
    let parsed = modules::parse_manifest("board", &files_of(manifest)).expect("valid manifest");
    let screen = |name: &str| {
        parsed
            .screens
            .iter()
            .find(|s| s.name == name)
            .expect("screen")
    };
    assert_eq!(
        screen("viewer")
            .subject
            .as_ref()
            .map(|t| kept(&t.declared())),
        Some(json!("file"))
    );
    assert_eq!(
        screen("explicit")
            .subject
            .as_ref()
            .map(|t| kept(&t.declared())),
        Some(json!("file"))
    );
    assert_eq!(
        screen("browser")
            .subject
            .as_ref()
            .map(|t| kept(&t.declared())),
        Some(json!("folder"))
    );
    let pair = screen("pair").subject.as_ref().expect("pair subject");
    assert!(pair.takes_located());
    assert_eq!(
        kept(&pair.declared()),
        json!({"items": [{"dir": "folder"}], "left": "file", "right?": "file"})
    );

    let cmd = parsed.command_named("compare").expect("compare");
    assert!(cmd.args.as_ref().expect("args").takes_located());
    assert!(cmd.result.as_ref().expect("result").takes_located());
    assert_eq!(
        kept(&cmd.result.as_ref().expect("result").declared()),
        json!({"clip": "file", "parent?": "folder"})
    );

    let ev = parsed.event_named("selected").expect("selected");
    assert!(ev.value.as_ref().expect("value").takes_located());
    let valid_event = br#"{"file":{"attn":"file","path":"/tmp/a.mp4","machine":"m-home"}}"#;
    ev.check_value(Some(valid_event)).expect("tagged file");
    let untagged_event = br#"{"file":{"path":"/tmp/a.mp4","machine":"m-home"}}"#;
    assert!(ev.check_value(Some(untagged_event)).is_err());
    let wrong_kind = br#"{"file":{"attn":"folder","path":"/tmp/dir","machine":"m-home"}}"#;
    let err = ev.check_value(Some(wrong_kind)).unwrap_err().to_string();
    assert!(
        err.contains("must be the path of a file, not a folder"),
        "{err}"
    );
    let missing_machine = br#"{"file":{"attn":"file","path":"/tmp/a.mp4"}}"#;
    assert!(ev.check_value(Some(missing_machine)).is_err());
    let extra_field =
        br#"{"file":{"attn":"file","path":"/tmp/a.mp4","machine":"m-home","label":"x"}}"#;
    ev.check_value(Some(extra_field))
        .expect("extra fields on a tagged value are kept");
}

#[test]
fn opens_refuses_a_conflicting_explicit_subject() {
    for subject in [r#""folder""#, r#"{ id = "string" }"#] {
        let manifest = format!(
            "name = \"board\"\ntitle = \"Board\"\n[screen.v]\nscript = \"board.luau\"\nplace = \"tile\"\nopens = [\"mp4\"]\nsubject = {subject}\n"
        );
        let Err(Error::Refused(refused)) =
            modules::parse_manifest("board", &files_of(manifest.as_bytes()))
        else {
            panic!("subject {subject} with opens must be refused");
        };
        assert!(
            refused
                .message
                .contains("opens already sets subject = \"file\". Remove subject or remove opens"),
            "{}",
            refused.message
        );
    }
}

#[test]
fn command_where_validates_home_subject_and_located_args() {
    let valid = br#"
name = "board"
title = "Board"
[program.w]
run = ["./w.sh"]
when = "on-call"
[command.at-home]
program = "w"
where = "home"
[command.on-subject]
program = "w"
where = "subject"
[command.on-arg]
program = "w"
where = "args.folder"
args = { "folder?" = "folder", tag = "string" }
[command.on-nested-arg]
program = "w"
where = "args.batch"
args = { batch = [{ clip = "file" }] }
"#;
    let parsed = modules::parse_manifest("board", &files_of(valid)).expect("valid where");
    assert_eq!(
        parsed.command_named("at-home").unwrap().where_runs,
        Some(modules::CommandWhere::Home)
    );
    assert_eq!(
        parsed.command_named("on-subject").unwrap().where_runs,
        Some(modules::CommandWhere::Subject)
    );
    assert_eq!(
        parsed.command_named("on-arg").unwrap().where_runs,
        Some(modules::CommandWhere::Arg("folder".into()))
    );
    assert_eq!(
        parsed.command_named("on-nested-arg").unwrap().where_runs,
        Some(modules::CommandWhere::Arg("batch".into()))
    );

    for (snippet, expected) in [
        (
            "where = \"outpost\"\n",
            "must be \"home\", \"subject\", or \"args.<field>\"",
        ),
        (
            "where = \"args.\"\nargs = { f = \"file\" }\n",
            "must be \"home\", \"subject\", or \"args.<field>\"",
        ),
        (
            "where = \"args.a.b\"\nargs = { a = { b = \"file\" } }\n",
            "must be \"home\", \"subject\", or \"args.<field>\"",
        ),
        (
            "where = \"args.missing\"\nargs = { f = \"file\" }\n",
            "names no field of args",
        ),
        ("where = \"args.missing\"\n", "names no field of args"),
        (
            "where = \"args.name\"\nargs = { name = \"string\" }\n",
            "holds a file or folder",
        ),
    ] {
        let manifest = format!(
            "name = \"board\"\ntitle = \"Board\"\n[program.w]\nrun = [\"./w.sh\"]\nwhen = \"on-call\"\n[command.go]\nprogram = \"w\"\n{snippet}"
        );
        let Err(Error::Refused(refused)) =
            modules::parse_manifest("board", &files_of(manifest.as_bytes()))
        else {
            panic!("{snippet} must be refused");
        };
        assert!(
            refused.message.contains(expected),
            "{snippet}: {}",
            refused.message
        );
    }
}

#[test]
fn tagged_values_parse_stamp_collect_and_rekey_without_guessing_untagged_fields() {
    let mut data = modules::decode_value(
        br#"{
            "fresh": {"attn": "file", "path": "/tmp/a/../b.mp4", "label": "take 1"},
            "kept": {"attn": "folder", "path": "/srv/out", "machine": "m-home"},
            "untagged": {"path": "/api", "machine": "m-old"},
            "nested": [{"attn": "file", "path": "/srv/c.mp4", "machine": "m-old", "note": "keep"}]
        }"#,
    )
    .expect("json");

    assert!(modules::stamp_untyped(&mut data, "m-studio"));
    assert!(!modules::stamp_untyped(&mut data, "m-other"));
    assert_eq!(
        kept(&data),
        json!({
            "fresh": {"attn": "file", "label": "take 1", "machine": "m-studio", "path": "/tmp/b.mp4"},
            "kept": {"attn": "folder", "machine": "m-home", "path": "/srv/out"},
            "untagged": {"path": "/api", "machine": "m-old"},
            "nested": [{"attn": "file", "machine": "m-old", "note": "keep", "path": "/srv/c.mp4"}]
        })
    );

    assert_eq!(
        modules::located_machines(&data),
        vec![
            "m-studio".to_string(),
            "m-home".to_string(),
            "m-old".to_string()
        ]
    );
    let found = modules::located_values("data", &data);
    assert_eq!(found.len(), 3);
    assert!(found.iter().all(|(at, _)| !at.contains("untagged")));

    assert!(modules::rekey_located(&mut data, "m-old", "m-new"));
    assert!(!modules::rekey_located(&mut data, "m-old", "m-new"));
    assert_eq!(
        kept(&data),
        json!({
            "fresh": {"attn": "file", "label": "take 1", "machine": "m-studio", "path": "/tmp/b.mp4"},
            "kept": {"attn": "folder", "machine": "m-home", "path": "/srv/out"},
            "untagged": {"path": "/api", "machine": "m-old"},
            "nested": [{"attn": "file", "machine": "m-new", "note": "keep", "path": "/srv/c.mp4"}]
        })
    );
}

#[test]
fn rekey_saved_updates_tagged_values_in_whole_and_split_files_without_touching_untagged() {
    let manifest_text = br#"
name = "browse"
title = "Browse"
[data.whole]
saved = true
[data.pages]
saved = true
split = true
"#;
    let manifest = modules::parse_manifest(
        "browse",
        &modules::Files::from([("module.toml".into(), manifest_text.to_vec())]),
    )
    .unwrap();
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().to_str().unwrap());
    attn_rt::files::here(|fs| {
        std::fs::create_dir_all(temp.path().join("work/.versions/browse")).unwrap();
        let mut tree = Tree::default();
        let whole_val = modules::decode_value(
            br#"{
                "clip": {"attn": "file", "machine": "old-id", "path": "/srv/a.mp4", "label": "take 1"},
                "untagged": {"machine": "old-id", "path": "/api"}
            }"#,
        )
        .unwrap();
        let split_val = modules::decode_value(
            br#"{
                "dir": {"attn": "folder", "machine": "old-id", "path": "/srv/dir"},
                "untagged": {"machine": "old-id", "path": "/api"}
            }"#,
        )
        .unwrap();
        tree.apply(Change::put(vec!["whole".into()], whole_val));
        tree.apply(Change::put(vec!["pages".into(), "p1".into()], split_val));
        store
            .save(
                fs,
                "work",
                &manifest,
                &tree,
                &[vec!["whole".into()], vec!["pages".into(), "p1".into()]],
            )
            .unwrap();

        let broken = temp.path().join("work/.data/browse/aaa-broken.json");
        std::fs::write(&broken, b"{}").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&broken, std::fs::Permissions::from_mode(0o000)).unwrap();
        }

        let errors = store.rekey_saved(fs, "old-id", "new-id");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&broken, std::fs::Permissions::from_mode(0o600)).unwrap();
            assert_eq!(errors.len(), 1);
            assert_eq!(errors[0].0, broken.to_str().unwrap());
        }
        assert!(store.rekey_saved(fs, "old-id", "new-id").is_empty());

        let reloaded = store.load_saved(fs, "work", &manifest).unwrap();
        let whole = kept(reloaded.get(&["whole"]).unwrap());
        let page = kept(reloaded.get(&["pages", "p1"]).unwrap());
        assert_eq!(whole["clip"]["machine"], "new-id");
        assert_eq!(whole["clip"]["label"], "take 1");
        assert_eq!(whole["untagged"]["machine"], "old-id");
        assert_eq!(page["dir"]["machine"], "new-id");
        assert_eq!(page["untagged"]["machine"], "old-id");
    });
}
