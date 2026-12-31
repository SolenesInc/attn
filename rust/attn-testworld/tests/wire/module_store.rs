#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs::{self, OpenOptions};
use std::os::unix::fs::symlink;
use std::process::Command;
use std::thread;

use attn_protocol::{
    ModuleForkResult, ModuleInstallResult, ModuleListResult, ModuleListing, ModuleNewResult,
    ModuleRemoveResult, ModuleRemovedEvent, ModuleSourceEvent, ModuleSourcesEvent,
    ModuleUndoResult, ProfileActionResultMessage, ProfileCreateMessage, ProfileSelectMessage,
};
use attn_testworld::{World, register_sessions};
use serde_json::json;
use uuid::Uuid;

const NOTES_MANIFEST: &str = "name  = \"notes\"\ntitle = \"Notes\"\n\n[data.notes]\nsaved = true\n";

fn screen_script(text: &str) -> String {
    format!(
        "local ui = require(\"@rune/ui\")\n\nreturn {{\n\trender = function()\n\t\treturn ui.text(\"{text}\")\n\tend,\n}}\n"
    )
}

fn board_manifest() -> &'static str {
    "name  = \"board\"\ntitle = \"Board\"\n\n[screen.board]\nscript = \"board.luau\"\nplace  = \"tile\"\n"
}

fn world_with_checker(script: &str) -> (World, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let checker = dir.path().join("checker");
    attn_test_programs::write_program(&checker, script, 0o755);
    let w = World::with_env(&[], &[("ATTN_MODULE_CHECK_BIN", checker.to_str().unwrap())]);
    (w, dir)
}

fn ok_checker() -> &'static str {
    "#!/bin/sh\nexit 0\n"
}

fn rejecting_bad_checker() -> &'static str {
    r#"#!/bin/sh
dir="$1"
shift 2
bad=0
for f in "$@"; do
  if grep -q "BAD_SCRIPT" "$dir/$f"; then
    printf '{"file":"%s","line":2,"text":"syntax error in %s"}\n' "$f" "$f"
    bad=1
  fi
done
exit "$bad"
"#
}

fn listed(cli: &attn_testworld::Client, name: &str) -> Option<ModuleListing> {
    let all: ModuleListResult = cli.run("module ls", json!({}));
    all.modules.into_iter().find(|m| m.name == name)
}

#[test]
fn local_module_new_writes_starter_files_without_registering_until_install() {
    let (mut w, _guard) = world_with_checker(ok_checker());
    let (app, cli) = (w.app(), w.client());
    app.set("modules_enabled", "true");

    let target = w.path("my-demo");
    let made: ModuleNewResult = cli.run("module new", json!({"module": "demo", "to": target}));
    assert_eq!(made.module, "demo");
    assert_eq!(made.folder, target.to_str().unwrap());
    assert_eq!(made.files, 2);
    assert!(target.join("module.toml").exists());
    assert!(target.join("demo.luau").exists());
    assert!(!target.join(".attn-pull").exists());
    assert!(
        listed(&cli, "demo").is_none(),
        "module new must not register the module"
    );

    let refused = cli.refusal("module new", json!({"module": "other", "to": target}));
    assert_eq!(refused.code, "exists", "{}", refused.message);

    let builtin_dir = w.path("builtin-collision");
    let refused = cli.refusal(
        "module new",
        json!({"module": "sessions", "to": builtin_dir}),
    );
    assert_eq!(refused.code, "exists", "{}", refused.message);
    assert!(!builtin_dir.exists());

    for bad in ["attn", "BadName", "../evil"] {
        let dir = w.path(&format!("bad-{}", bad.replace('/', "_")));
        let refused = cli.refusal("module new", json!({"module": bad, "to": dir}));
        assert_eq!(refused.code, "bad_name", "{bad}: {}", refused.message);
        if bad == "attn" {
            assert!(
                refused.message.contains("attn's own screen data"),
                "{bad}: {}",
                refused.message
            );
        }
    }

    let installed: ModuleInstallResult = cli.run("module install", json!({"source": target}));
    assert!(installed.made && installed.ran);
    assert_eq!(installed.version, 1);
    assert_eq!(
        installed.source.kind,
        attn_protocol::ModuleOriginKind::Folder
    );
    assert!(installed.previous_source.is_none());
    assert_eq!(installed.has_tile_screen, Some(true));
    assert_eq!(listed(&cli, "demo").unwrap().running, 1);

    let again_dir = w.path("demo-again");
    let refused = cli.refusal("module new", json!({"module": "demo", "to": again_dir}));
    assert_eq!(refused.code, "exists", "{}", refused.message);
    assert!(!again_dir.exists());
}

#[test]
fn legacy_home_module_folder_is_preserved_untouched_across_lifecycle() {
    let (mut w, _guard) = world_with_checker(ok_checker());
    let app = w.app();
    app.set("modules_enabled", "true");
    let profile = app.selected_profile();

    let modules_root = w.data().join("modules").join(&profile);
    let legacy_notes = modules_root.join("notes");
    let legacy_only = modules_root.join("legacy-only");
    let legacy_sessions = modules_root.join("sessions");
    for (dir, content) in [
        (&legacy_notes, "my legacy notes draft"),
        (&legacy_only, "my legacy only draft"),
        (&legacy_sessions, "my legacy sessions draft"),
    ] {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("draft.txt"), content).unwrap();
    }

    w.restart();
    let cli = w.client();
    assert!(listed(&cli, "legacy-only").is_none());
    assert_eq!(
        fs::read_to_string(legacy_only.join("draft.txt")).unwrap(),
        "my legacy only draft"
    );

    let src = w.write_folder("notes-src", &[("module.toml", NOTES_MANIFEST)]);
    let _: ModuleInstallResult = cli.run("module install", json!({"source": src}));
    fs::write(
        src.join("module.toml"),
        NOTES_MANIFEST.replace("Notes", "Notes 2"),
    )
    .unwrap();
    let _: ModuleInstallResult = cli.run("module reload", json!({"module": "notes"}));
    let _: ModuleUndoResult = cli.run("module undo", json!({"module": "notes"}));
    let _: ModuleRemoveResult = cli.run("module remove", json!({"module": "notes"}));
    assert_eq!(
        fs::read_to_string(legacy_notes.join("draft.txt")).unwrap(),
        "my legacy notes draft"
    );

    let copy = w.path("sessions-copy");
    let _: ModuleForkResult = cli.run("module fork", json!({"module": "sessions", "to": copy}));
    let luau = fs::read_to_string(copy.join("sessions.luau")).unwrap();
    fs::write(copy.join("sessions.luau"), format!("{luau}\n-- edited\n")).unwrap();
    let _: ModuleInstallResult = cli.run("module install", json!({"source": copy}));
    let _: ModuleUndoResult = cli.run("module restore", json!({"module": "sessions"}));
    assert_eq!(
        fs::read_to_string(legacy_sessions.join("draft.txt")).unwrap(),
        "my legacy sessions draft"
    );
}

#[test]
fn undo_goes_back_and_forth_and_refuses_invalid_targets() {
    let (mut w, _guard) = world_with_checker(ok_checker());
    let (app, cli) = (w.app(), w.client());
    app.set("modules_enabled", "true");

    let src = w.path("board-src");
    let _: ModuleNewResult = cli.run("module new", json!({"module": "board", "to": src}));
    let _: ModuleInstallResult = cli.run("module install", json!({"source": src}));
    app.await_event("module_source", |event: &ModuleSourceEvent| {
        event.module == "board" && event.version == 1
    });

    fs::write(src.join("board.luau"), screen_script("second")).unwrap();
    fs::write(src.join("rows.luau"), "return {}\n").unwrap();
    let _: ModuleInstallResult = cli.run("module reload", json!({"module": "board"}));
    app.await_event("module_source", |event: &ModuleSourceEvent| {
        event.module == "board" && event.version == 2
    });

    for (to, want_running) in [(None, 1), (Some(2), 2), (None, 1)] {
        let mut args = json!({"module": "board"});
        if let Some(to) = to {
            args["to"] = json!(to);
        }
        let undone: ModuleUndoResult = cli.run("module undo", args);
        assert!(undone.ran, "{undone:?}");
        assert_eq!(undone.module.running, want_running);
        app.await_event("module_source", |event: &ModuleSourceEvent| {
            event.module == "board" && event.version == want_running
        });
    }

    assert_eq!(
        cli.refusal("module undo", json!({"module": "board"})).code,
        "nothing_to_undo"
    );
    assert_eq!(
        cli.refusal("module undo", json!({"module": "board", "to": 99}))
            .code,
        "not_found"
    );
    assert_eq!(
        cli.refusal("module undo", json!({"module": "board", "to": 0}))
            .code,
        "not_built_in"
    );
}

#[test]
fn restore_keeps_the_profiles_versions() {
    let (mut w, _guard) = world_with_checker(ok_checker());
    let (app, cli) = (w.app(), w.client());
    app.set("modules_enabled", "true");
    let sources = app.await_event("module_sources", |event: &ModuleSourcesEvent| {
        event.modules.iter().any(|m| m.module == "sessions")
    });
    let shipped = sources
        .modules
        .iter()
        .find(|m| m.module == "sessions")
        .unwrap();
    assert_eq!(shipped.built_in, Some(true));
    let shipped_luau = shipped.files["sessions.luau"].clone();

    let copy = w.path("sessions-copy");
    let _: ModuleForkResult = cli.run("module fork", json!({"module": "sessions", "to": copy}));
    let edited = format!("{shipped_luau}\n-- mine\n");
    fs::write(copy.join("sessions.luau"), &edited).unwrap();
    let _: ModuleInstallResult = cli.run("module install", json!({"source": copy}));
    let v1 = app.await_event("module_source", |event: &ModuleSourceEvent| {
        event.module == "sessions" && event.version == 1
    });
    assert_ne!(v1.built_in, Some(true));

    let restored: ModuleUndoResult = cli.run("module restore", json!({"module": "sessions"}));
    assert!(restored.ran);
    assert_eq!(restored.module.running, 0);
    assert_eq!(restored.module.versions.len(), 1);
    let back0 = app.await_event("module_source", |event: &ModuleSourceEvent| {
        event.module == "sessions" && event.version == 0
    });
    assert_eq!(back0.built_in, Some(true));
    assert_eq!(back0.files["sessions.luau"], shipped_luau);

    let back1: ModuleUndoResult = cli.run("module undo", json!({"module": "sessions", "to": 1}));
    assert!(back1.ran);
    assert_eq!(back1.module.running, 1);
    assert_eq!(back1.module.versions.len(), 1);
    let v1_again = app.await_event("module_source", |event: &ModuleSourceEvent| {
        event.module == "sessions" && event.version == 1
    });
    assert_eq!(v1_again.files["sessions.luau"], edited);

    let restored2: ModuleUndoResult = cli.run("module restore", json!({"module": "sessions"}));
    assert_eq!(restored2.module.running, 0);
    assert_eq!(restored2.module.versions.len(), 1);
    let back_to_one: ModuleUndoResult = cli.run("module undo", json!({"module": "sessions"}));
    assert_eq!(back_to_one.module.running, 1);
    let back_to_shipped: ModuleUndoResult = cli.run("module undo", json!({"module": "sessions"}));
    assert_eq!(back_to_shipped.module.running, 0);
    let back_to_one_again: ModuleUndoResult = cli.run("module undo", json!({"module": "sessions"}));
    assert_eq!(back_to_one_again.module.running, 1);
    let popped_to_shipped: ModuleUndoResult = cli.run("module undo", json!({"module": "sessions"}));
    assert_eq!(popped_to_shipped.module.running, 0);
    assert_eq!(
        cli.refusal("module undo", json!({"module": "sessions"}))
            .code,
        "nothing_to_undo"
    );
}

#[test]
fn while_a_module_is_checked_others_answer_and_its_undo_waits() {
    let dir = tempfile::tempdir().unwrap();
    let holding = dir.path().join("holding");
    let released = dir.path().join("released");
    for fifo in [&holding, &released] {
        assert!(Command::new("mkfifo").arg(fifo).status().unwrap().success());
    }
    let checker_script = format!(
        "#!/bin/sh\ngrep -q 'HOLD_CHECK' \"$1/$2.luau\" || exit 0\necho \"$2\" > \"{}\"\nread -r _ < \"{}\"\n",
        holding.display(),
        released.display()
    );
    let (mut w, _guard) = world_with_checker(&checker_script);
    let (app, cli) = (w.app(), w.client());
    app.set("modules_enabled", "true");

    let board = w.path("board-src");
    let other = w.path("other-src");
    let _: ModuleNewResult = cli.run("module new", json!({"module": "board", "to": board}));
    let _: ModuleNewResult = cli.run("module new", json!({"module": "other", "to": other}));
    let _: ModuleInstallResult = cli.run("module install", json!({"source": board}));
    let _: ModuleInstallResult = cli.run("module install", json!({"source": other}));

    let awaits_turn = w.pause_at("module-awaits-turn");
    fs::write(board.join("board.luau"), screen_script("HOLD_CHECK")).unwrap();
    let install_cli = w.client();
    let board_for_install = board.clone();
    let installing = thread::spawn(move || {
        install_cli
            .run::<ModuleInstallResult>("module install", json!({"source": board_for_install}))
    });

    let who = fs::read_to_string(&holding).unwrap();
    assert_eq!(who.trim(), "board");

    assert_eq!(listed(&cli, "board").unwrap().running, 1);
    fs::write(other.join("other.luau"), screen_script("meanwhile")).unwrap();
    let other_v2: ModuleInstallResult = cli.run("module reload", json!({"module": "other"}));
    assert_eq!(other_v2.version, 2);

    let undo_cli = w.client();
    let undoing = thread::spawn(move || {
        undo_cli.run::<ModuleUndoResult>("module undo", json!({"module": "board"}))
    });
    awaits_turn.held().release();

    let _ = OpenOptions::new().write(true).open(&released).unwrap();
    let installed = installing.join().unwrap();
    assert_eq!(installed.version, 2);
    let undone = undoing.join().unwrap();
    assert_eq!(undone.module.running, 1);
    assert_eq!(undone.module.versions.len(), 2);
}

#[test]
fn modules_run_a_whole_installed_folder_or_change_nothing() {
    let (mut w, _guard) = world_with_checker(rejecting_bad_checker());
    let (app, cli) = (w.app(), w.client());
    app.set("modules_enabled", "true");
    register_sessions(&w, &cli, &["s1"]);

    let kept = w.write_folder(
        "repo-board",
        &[
            ("module.toml", board_manifest()),
            ("board.luau", &screen_script("one")),
        ],
    );
    let made: ModuleInstallResult = cli.run_as("s1", "module install", json!({"source": kept}));
    assert!(made.made && made.ran && made.module == "board" && made.version == 1);

    let first_fork = w.path("first-fork");
    let _: ModuleForkResult = cli.run_as(
        "s1",
        "module fork",
        json!({"module": "board", "to": first_fork}),
    );
    assert_eq!(
        cli.refusal("module fork", json!({"module": "board", "to": first_fork}))
            .code,
        "exists"
    );

    let copied = w.path("copy");
    let _: ModuleForkResult = cli.run_as(
        "s1",
        "module fork",
        json!({"module": "board", "to": copied}),
    );
    fs::write(copied.join("board.luau"), "BAD_SCRIPT\n").unwrap();
    let refused = cli.refusal("module install", json!({"source": copied}));
    assert_eq!(refused.code, "bad_script");
    assert!(
        refused.message.contains("board.luau:2"),
        "{}",
        refused.message
    );
    assert_eq!(listed(&cli, "board").unwrap().running, 1);

    fs::write(copied.join("board.luau"), screen_script("two")).unwrap();
    fs::write(
        copied.join("module.toml"),
        board_manifest().replace("tile", "window"),
    )
    .unwrap();
    let refused = cli.refusal("module install", json!({"source": copied}));
    assert_eq!(refused.code, "bad_manifest");
    assert!(refused.message.contains("window"), "{}", refused.message);

    fs::write(copied.join("module.toml"), board_manifest()).unwrap();
    fs::write(copied.join("board.luau"), screen_script("two")).unwrap();
    let second: ModuleInstallResult = cli.run_as("s1", "module install", json!({"source": copied}));
    assert!(second.made && second.ran && second.version == 2);
    assert_eq!(
        second
            .previous_source
            .as_ref()
            .and_then(|s| s.path.as_deref()),
        kept.to_str()
    );

    fs::write(copied.join("board.luau"), screen_script("three")).unwrap();
    let third: ModuleInstallResult = cli.run_as("s1", "module reload", json!({"module": "board"}));
    assert!(third.made && third.ran && third.version == 3);

    let again: ModuleInstallResult = cli.run_as("s1", "module install", json!({"source": kept}));
    assert!(!again.made && again.ran && again.version == 1);
    let board = listed(&cli, "board").unwrap();
    assert_eq!(board.versions.len(), 3);
    for v in &board.versions {
        let maker = v.made_by.as_ref().expect("made_by");
        assert_eq!(maker.kind, attn_protocol::ModuleMakerKind::Agent);
        assert_eq!(maker.session_id.as_deref(), Some("s1"));
    }

    for bad in ["../x", "attn", "Board", ""] {
        let dir = w.write_folder(
            &format!("bad-name-{}", bad.replace('/', "_")),
            &[("module.toml", &format!("name = \"{bad}\"\ntitle = \"X\"\n"))],
        );
        assert_eq!(
            cli.refusal("module install", json!({"source": dir})).code,
            "bad_name"
        );
    }

    fs::write(kept.join("model.bin"), vec![b'x'; 4 << 20]).unwrap();
    let refused = cli.refusal("module install", json!({"source": kept}));
    assert_eq!(refused.code, "too_large");
    assert!(
        refused.message.contains("attn module files"),
        "{}",
        refused.message
    );
}

#[test]
fn applied_module_reaches_app_stays_in_profile_and_ignores_dotfiles_except_luaurc() {
    let (mut w, _guard) = world_with_checker(ok_checker());
    let (app, cli) = (w.app(), w.client());
    register_sessions(&w, &cli, &["s1"]);
    app.set("modules_enabled", "true");

    let src = w.write_folder("notes-src", &[("module.toml", NOTES_MANIFEST)]);
    let v1: ModuleInstallResult = cli.run_as("s1", "module install", json!({"source": src}));
    assert_eq!(v1.version, 1);
    let sent = app.await_event("module_source", |event: &ModuleSourceEvent| {
        event.module == "notes" && event.version == 1
    });
    assert_eq!(sent.files["module.toml"], NOTES_MANIFEST);
    assert_eq!(
        sent.origin.as_ref().map(|o| o.kind.as_str()),
        Some("folder")
    );

    fs::write(src.join(".DS_Store"), "finder").unwrap();
    fs::write(src.join(".draft.luau"), "return {}").unwrap();
    fs::create_dir_all(src.join(".git")).unwrap();
    fs::write(src.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    let same: ModuleInstallResult = cli.run_as("s1", "module reload", json!({"module": "notes"}));
    assert!(!same.made && !same.ran && same.version == 1);

    fs::write(src.join(".luaurc"), r#"{"languageMode":"strict"}"#).unwrap();
    let v2: ModuleInstallResult = cli.run_as("s1", "module reload", json!({"module": "notes"}));
    assert!(v2.made && v2.ran && v2.version == 2);
    let sent2 = app.await_event("module_source", |event: &ModuleSourceEvent| {
        event.module == "notes" && event.version == 2
    });
    assert!(sent2.files.contains_key(".luaurc"));
    assert!(!sent2.files.contains_key(".draft.luau"));

    let bad_src = w.write_folder(
        "keep-src",
        &[("module.toml", "name = \"keep\"\ntitle = \"Keep\"\n")],
    );
    symlink("/etc/hostname", bad_src.join("link")).unwrap();
    let refused = cli.refusal("module install", json!({"source": bad_src}));
    assert_eq!(refused.code, "bad_folder");
    assert!(refused.message.starts_with("link: "), "{}", refused.message);

    assert_eq!(
        cli.refusal("module remove", json!({"module": "sessions"}))
            .code,
        "built_in"
    );
    assert_eq!(
        cli.refusal("module restore", json!({"module": "notes"}))
            .code,
        "not_built_in"
    );

    assert!(listed(&cli, "bots").is_none());
    for cmd in ["module show", "module fork", "module new"] {
        let refused = cli.refusal(cmd, json!({"module": "bots"}));
        assert!(
            refused.message.contains("bots_enabled"),
            "{cmd}: {}",
            refused.message
        );
    }
    app.set("bots_enabled", "true");
    assert!(listed(&cli, "bots").is_none());
    app.set("chat_agents_enabled", "true");
    app.await_event("module_source", |event: &ModuleSourceEvent| {
        event.module == "bots" && event.version == 0
    });
    assert!(listed(&cli, "bots").is_some());
    app.set("bots_enabled", "false");
    app.await_event("module_removed", |event: &ModuleRemovedEvent| {
        event.module == "bots"
    });
    assert!(listed(&cli, "bots").is_none());
    app.set("bots_enabled", "true");
    app.await_event("module_source", |event: &ModuleSourceEvent| {
        event.module == "bots" && event.version == 0
    });
    assert!(listed(&cli, "bots").is_some());

    let create = ProfileCreateMessage {
        name: "Side".into(),
        request_id: Uuid::new_v4().to_string(),
        ..ProfileCreateMessage::new()
    };
    let made = app.request(
        &create,
        "profile_action_result",
        |r: &ProfileActionResultMessage| r.request_id == create.request_id,
    );
    let side_id = made.profile.unwrap().id;
    let fresh = w.app();
    let select = ProfileSelectMessage {
        profile_id: side_id.clone(),
        request_id: Uuid::new_v4().to_string(),
        ..ProfileSelectMessage::new()
    };
    fresh.send(&select);
    let side_sources = fresh.await_event("module_sources", |event: &ModuleSourcesEvent| {
        event.profile_id == side_id
    });
    assert!(side_sources.modules.iter().any(|m| m.module == "sessions"));
    assert!(!side_sources.modules.iter().any(|m| m.module == "notes"));

    let _: ModuleRemoveResult = cli.run_as("s1", "module remove", json!({"module": "notes"}));
    app.await_event("module_removed", |event: &ModuleRemovedEvent| {
        event.module == "notes"
    });
    let listed_s1 = cli
        .run_as::<ModuleListResult>("s1", "module ls", json!({}))
        .modules
        .into_iter()
        .find(|m| m.name == "notes");
    assert!(listed_s1.is_none());
}
