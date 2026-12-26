use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use attn_app::{Action, Binding, Keymap};
use attn_protocol::{
    BrowseDirectoryResultMessage, Desktop, DesktopPane, DirectoryEntry, GetRepoInfoResultMessage,
    Harness, InitialStateMessage, InspectPathResultMessage, LaunchStep, PathInspection, Profile,
    ProfileArrangementChangedMessage, RecentLocation, RecentLocationsResultMessage, RepoInfo,
    Session, SessionLaunch, SessionRegisteredMessage, SessionStateChangedMessage,
    SettingsUpdatedMessage, SpawnResultMessage, Worktree,
};
use attn_testkit::{Daemon, Node, Request, Target, World, key_event, message};
use rune::{Key, KeyEvent, Mods};
use serde_json::Value;

const HOME: &str = "/home/me";

fn pane(desktop: &str, id: &str) -> DesktopPane {
    DesktopPane {
        desktop_id: desktop.into(),
        pane_id: id.into(),
        runtime_id: format!("rt-{id}"),
        session_id: format!("s-{id}"),
        title: format!("Agent {id}"),
        kind: "agent".into(),
    }
}

fn desktop(id: &str, name: &str, panes: Vec<DesktopPane>) -> Desktop {
    Desktop {
        id: id.into(),
        name: name.into(),
        active_pane_id: panes.first().map(|p| p.pane_id.clone()).unwrap_or_default(),
        panes,
        profile_id: "work".into(),
        ..Desktop::default()
    }
}

/// The harness the user picked in an earlier picker, which every world starts with unless the
/// test names another or starts from [`never_picked`].
const LAST_PICK: (&str, &str) = ("new_session_agent", "claude");

fn initial(desktops: Vec<Desktop>, settings: &[(&str, &str)]) -> InitialStateMessage {
    let picked: Vec<_> = std::iter::once(LAST_PICK)
        .chain(settings.iter().copied())
        .collect();
    never_picked(desktops, &picked)
}

fn never_picked(desktops: Vec<Desktop>, settings: &[(&str, &str)]) -> InitialStateMessage {
    InitialStateMessage {
        selected_profile_id: Some("work".into()),
        profiles: Some(vec![Profile {
            id: "work".into(),
            name: "Work".into(),
            current_desktop_id: desktops[0].id.clone(),
            ..Profile::default()
        }]),
        desktops: Some(desktops),
        settings: Some(
            settings
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect::<BTreeMap<_, _>>(),
        ),
        ..InitialStateMessage::new()
    }
}

fn recent(path: &str) -> RecentLocation {
    RecentLocation {
        path: path.into(),
        last_seen: "2026-11-01T10:00:00Z".into(),
        use_count: 1,
        ..RecentLocation::default()
    }
}

fn harness_item(id: &str, name: &str, installation: &str, yolo: bool) -> Harness {
    Harness {
        id: id.into(),
        name: name.into(),
        terminal: Some(attn_protocol::HarnessAdapter {
            installation: installation.into(),
            offered: true,
            options: attn_protocol::HarnessOptions {
                yolo,
                ..attn_protocol::HarnessOptions::default()
            },
            ..attn_protocol::HarnessAdapter::default()
        }),
        ..Harness::default()
    }
}

fn push_harnesses(world: &mut World, harnesses: Vec<Harness>) {
    world.daemon.emit(attn_protocol::HarnessCatalogMessage {
        harnesses,
        ..attn_protocol::HarnessCatalogMessage::new()
    });
    world.settle();
}

fn recents(paths: &[&str]) -> Value {
    message(RecentLocationsResultMessage {
        success: true,
        home_path: Some(HOME.into()),
        recent_locations: paths.iter().map(|p| recent(p)).collect(),
        ..RecentLocationsResultMessage::new()
    })
}

/// What the daemon says of a path: a folder outside any repository, unless `missing`.
fn folder(request: &Request) -> Value {
    let path = request["path"].as_str().unwrap().to_owned();
    message(InspectPathResultMessage {
        success: true,
        inspection: Some(PathInspection {
            exists: true,
            is_directory: true,
            input_path: path.clone(),
            resolved_path: path,
            home_path: Some(HOME.into()),
            ..PathInspection::default()
        }),
        ..InspectPathResultMessage::new()
    })
}

fn placed(request: &Request) -> Value {
    message(SpawnResultMessage {
        id: request["id"].as_str().unwrap().into(),
        success: true,
        desktop_id: request["placement"]["desktop_id"]
            .as_str()
            .map(str::to_owned),
        pane_id: Some("p-new".into()),
        ..SpawnResultMessage::new()
    })
}

fn listing(directory: &str, children: &[&str]) -> Value {
    message(BrowseDirectoryResultMessage {
        success: true,
        directory: directory.into(),
        home_path: Some(HOME.into()),
        entries: children
            .iter()
            .map(|name| DirectoryEntry {
                name: (*name).into(),
                path: format!("{}/{name}", directory.trim_end_matches('/')),
                is_dir: true,
                ..DirectoryEntry::default()
            })
            .collect(),
        ..BrowseDirectoryResultMessage::new()
    })
}

/// A daemon that knows two harnesses, lists `recent` paths, browses nothing, says every path
/// is a plain folder, places every spawn, and keeps the settings the app sets.
fn daemon(state: InitialStateMessage, recent: &'static [&'static str]) -> Daemon {
    let settings = Arc::new(Mutex::new(state.settings.clone().unwrap_or_default()));
    let daemon = Daemon::scripted().state(state);
    daemon
        .on("set_setting", move |r| {
            let mut settings = settings.lock().unwrap();
            let key = r["key"].as_str().unwrap().to_owned();
            settings.insert(key.clone(), r["value"].as_str().unwrap().to_owned());
            message(SettingsUpdatedMessage {
                changed_key: Some(key),
                settings: Some(settings.clone()),
                ..SettingsUpdatedMessage::new()
            })
        })
        .on("get_recent_locations", move |_| recents(recent))
        .on("browse_directory", |r| {
            listing(r["input_path"].as_str().unwrap(), &[])
        })
        .on("inspect_path", folder)
        .on("spawn_session", placed);
    daemon
}

/// A desktop with one agent on it, so ⌘N opens the dialog over it.
fn busy_desktop(recent: &'static [&'static str]) -> World {
    busy_desktop_with(recent, &[])
}

fn busy_desktop_with(recent: &'static [&'static str], settings: &[(&str, &str)]) -> World {
    on_busy_desktop(initial(busy(), settings), recent)
}

fn busy() -> Vec<Desktop> {
    vec![desktop("d1", "Desktop 1", vec![pane("d1", "p1")])]
}

fn on_busy_desktop(state: InitialStateMessage, recent: &'static [&'static str]) -> World {
    let mut world = World::start(daemon(state, recent));
    world.open_desktop();
    world
}

/// What the harness toggle says once a start found no harness chosen.
fn asks_for_harness(world: &World, which: &str) -> Option<String> {
    world
        .screen()
        .find(Target::key(format!("{which}.agents.needed")))
        .and_then(|n| n.name)
}

fn choose_one() -> String {
    let keys = rune::Chord::parse("alt+1")
        .unwrap()
        .label_on(attn_testkit::platform());
    let last = rune::Chord::parse("alt+9")
        .unwrap()
        .label_on(attn_testkit::platform());
    format!("Choose a harness ({keys}–{last})")
}

/// Holds every `cmd` the app sends, unanswered, for the test to answer with `reply_to`.
fn hold(world: &World, cmd: &str) -> Arc<Mutex<Vec<Request>>> {
    let held: Arc<Mutex<Vec<Request>>> = Arc::default();
    let keep = held.clone();
    world.daemon.on(cmd, move |r| {
        keep.lock().unwrap().push(r.clone());
    });
    held
}

fn agents(world: &World) -> Vec<(String, bool, bool)> {
    world
        .screen()
        .all(Target::role("radio-button"))
        .into_iter()
        .filter(|n| {
            n.key
                .as_deref()
                .is_some_and(|k| k.starts_with("new-session.agent."))
        })
        .map(|n| {
            (
                n.name.clone().unwrap_or_default(),
                n.is("checked"),
                n.is("disabled"),
            )
        })
        .collect()
}

fn chosen(world: &World) -> String {
    agents(world)
        .into_iter()
        .find(|(_, checked, _)| *checked)
        .map(|(name, ..)| name)
        .unwrap_or_default()
}

fn title(world: &World) -> String {
    let title = world.screen().get(Target::key("new-session.title"));
    title.name.unwrap_or_default()
}

fn agent_names(world: &World) -> Vec<String> {
    agents(world).into_iter().map(|(name, ..)| name).collect()
}

fn saved(world: &World, key: &str) -> Vec<String> {
    world
        .daemon
        .sent_of("set_setting")
        .iter()
        .filter(|r| r["key"] == key)
        .map(|r| r["value"].as_str().unwrap().to_owned())
        .collect()
}

fn yolo(world: &World) -> Node {
    world.screen().get(Target::key("new-session.yolo"))
}

fn launch_typed(world: &mut World, path: &str) -> Request {
    type_path(world, path);
    press(world, Key::Enter);
    spawns(world).pop().expect("the picker launched")
}

fn open_dialog(world: &mut World) {
    press_action(world, &Action::SessionNew);
    assert!(
        dialog_open(world),
        "the new-session key opened no picker:\n{}",
        world.screen()
    );
}

fn press_action(world: &mut World, action: &Action) {
    let ev = match Keymap::from_setting(None, attn_testkit::platform()).binding(action) {
        Some(Binding::Chord(chord)) => key_event(&chord),
        other => panic!("{} has no single chord: {other:?}", action.id()),
    };
    world.gesture(|app| app.key(ev));
}

fn dialog_open(world: &World) -> bool {
    world.screen().find(Target::key("new-session")).is_some()
}

fn press(world: &mut World, key: Key) {
    world.gesture(|app| {
        app.key(KeyEvent {
            key,
            mods: Mods::default(),
        })
    });
}

fn type_path(world: &mut World, text: &str) {
    world.gesture(|app| app.type_text(text));
    world.advance(Duration::from_millis(200));
}

fn field_text(world: &World, which: &str) -> String {
    world
        .screen()
        .get(Target::key(format!("{which}.path.field")))
        .value
        .unwrap_or_default()
}

fn sent(world: &World, cmd: &str, field: &str) -> Vec<String> {
    world
        .daemon
        .sent_of(cmd)
        .iter()
        .map(|r| r[field].as_str().unwrap_or_default().to_owned())
        .collect()
}

fn spawns(world: &World) -> Vec<Request> {
    world.daemon.sent_of("spawn_session")
}

fn rest(world: &mut World) {
    world.advance(Duration::from_secs(6));
    assert!(world.runtime_is_at_rest());
}

fn row_names(world: &World, which: &str) -> Vec<String> {
    world
        .screen()
        .all(Target::role("list-box-option"))
        .into_iter()
        .filter(|n| {
            n.key
                .as_deref()
                .is_some_and(|k| k.starts_with(&format!("{which}.row.")))
        })
        .filter_map(|n| n.name)
        .collect()
}

#[test]
fn trailing_slashes_and_home_are_resolved_before_inspecting_and_the_root_stays_the_root() {
    for (typed, inspected) in [
        ("/tmp/project/", "/tmp/project"),
        ("~/", HOME),
        ("~/src", "/home/me/src"),
        ("/", "/"),
    ] {
        let mut world = busy_desktop(&["/home/me/src/attn"]);
        open_dialog(&mut world);
        type_path(&mut world, typed);
        press(&mut world, Key::Enter);
        assert_eq!(sent(&world, "inspect_path", "path"), [inspected], "{typed}");
        assert_eq!(spawns(&world)[0]["cwd"], inspected, "{typed}");
        rest(&mut world);
    }
}

#[test]
fn with_no_harness_ever_picked_none_is_chosen_and_enter_starts_nothing_until_one_is() {
    let mut world = on_busy_desktop(never_picked(busy(), &[]), &[]);
    push_harnesses(
        &mut world,
        vec![
            harness_item("claude", "Claude Code", "installed", true),
            harness_item("codex", "Codex", "installed", true),
            harness_item("plug", "Plug", "missing", false),
        ],
    );
    open_dialog(&mut world);

    assert_eq!(
        agents(&world),
        [
            ("Claude Code".into(), false, false),
            ("Codex".into(), false, false),
            ("Plug".into(), false, true),
        ]
    );
    type_path(&mut world, "/srv/app");
    press(&mut world, Key::Enter);
    assert!(spawns(&world).is_empty());
    assert_eq!(asks_for_harness(&world, "new-session"), Some(choose_one()));

    world.gesture(|app| app.press("alt+1"));
    assert_eq!(chosen(&world), "Claude Code");
    assert_eq!(asks_for_harness(&world, "new-session"), None);
    press(&mut world, Key::Enter);
    let spawned = spawns(&world);
    assert_eq!(spawned.len(), 1);
    assert_eq!(spawned[0]["agent"], "claude");
    assert_eq!(spawned[0]["cwd"], "/srv/app");
    rest(&mut world);
}

#[test]
fn a_last_pick_that_is_missing_chooses_neither_another_harness_nor_terminal() {
    let mut world = busy_desktop_with(&[], &[("new_session_agent", "claude")]);
    push_harnesses(
        &mut world,
        vec![
            harness_item("claude", "Claude Code", "missing", true),
            harness_item("codex", "Codex", "missing", true),
            harness_item("plug", "Plug", "installed", false),
        ],
    );
    open_dialog(&mut world);
    assert_eq!(chosen(&world), "");
    type_path(&mut world, "/srv/app");
    press(&mut world, Key::Enter);
    assert!(spawns(&world).is_empty());
    assert_eq!(asks_for_harness(&world, "new-session"), Some(choose_one()));
    rest(&mut world);

    let mut world = on_busy_desktop(never_picked(busy(), &[]), &[]);
    push_harnesses(
        &mut world,
        vec![
            harness_item("claude", "Claude Code", "missing", true),
            harness_item("codex", "Codex", "missing", true),
        ],
    );
    open_dialog(&mut world);
    assert_eq!(chosen(&world), "");
    rest(&mut world);
}

#[test]
fn launches_an_available_interactive_plugin_offered_in_the_catalog() {
    let mut world = busy_desktop_with(&[], &[]);
    let mut listed = attn_testkit::built_in_harnesses();
    listed.push(harness_item(
        "interactive",
        "Interactive",
        "installed",
        false,
    ));
    push_harnesses(&mut world, listed);
    open_dialog(&mut world);
    assert_eq!(agent_names(&world), ["Claude Code", "Codex", "Interactive"]);

    world.gesture(|app| app.press("alt+3"));
    assert_eq!(chosen(&world), "Interactive");
    let spawned = launch_typed(&mut world, "/srv/app");

    assert_eq!(spawned["agent"], "interactive");
    assert_eq!(spawned["kind"], "terminal");
    rest(&mut world);
}

/// The built-in harnesses with chats on, and a harness whose terminal is off, so that it runs only
/// in a chat.
fn chats_on() -> Vec<Harness> {
    let mut listed = attn_testkit::built_in_harnesses();
    for h in &mut listed {
        if let Some(chat) = h.chat.as_mut() {
            chat.offered = true;
        }
    }
    let mut opencode = harness_item("opencode", "OpenCode", "installed", false);
    opencode.chat = opencode.terminal.clone();
    if let Some(terminal) = opencode.terminal.as_mut() {
        terminal.offered = false;
    }
    listed.push(opencode);
    listed
}

/// What the switch between CLIs and chats offers, in its order, and which it is on.
fn runs(world: &World) -> Vec<(String, bool)> {
    (world.screen().all(Target::role("radio-button")).into_iter())
        .filter(|n| (n.key.as_deref()).is_some_and(|k| k.starts_with("new-session.runs.")))
        .map(|n| (n.name.clone().unwrap_or_default(), n.is("checked")))
        .collect()
}

fn launcher_listing(lists: &str) -> World {
    let mut world = busy_desktop_with(&[], &[("launcher_lists", lists)]);
    push_harnesses(&mut world, chats_on());
    open_dialog(&mut world);
    world
}

fn on(name: &str) -> (String, bool) {
    (name.into(), true)
}

fn off(name: &str) -> (String, bool) {
    (name.into(), false)
}

#[test]
fn the_launcher_lists_the_harnesses_of_the_side_its_switch_is_on_and_number_keys_follow_the_list() {
    let mut world = launcher_listing("clis_first");
    assert_eq!(runs(&world), [on("CLI"), off("Chat")]);
    assert_eq!(agent_names(&world), ["Claude Code", "Codex"]);

    world.gesture(|app| app.press("alt+c"));
    assert_eq!(runs(&world), [off("CLI"), on("Chat")]);
    assert_eq!(agent_names(&world), ["Claude Code", "Codex", "OpenCode"]);
    world.gesture(|app| app.press("alt+3"));
    assert_eq!(chosen(&world), "OpenCode");

    world.gesture(|app| app.click(Target::key("new-session.runs.terminal")));
    assert_eq!(runs(&world), [on("CLI"), off("Chat")]);
    assert_eq!(
        chosen(&world),
        "Claude Code",
        "each side keeps its own pick"
    );

    world.gesture(|app| app.click(Target::key("new-session.runs.chat")));
    assert_eq!(chosen(&world), "OpenCode");
    let spawned = launch_typed(&mut world, "/srv/app");
    assert_eq!(spawned["agent"], "opencode");
    assert_eq!(spawned["kind"], "chat");
}

#[test]
fn a_press_on_the_footers_terminal_or_note_does_what_its_keys_do() {
    let footer = |world: &mut World, says: &str| {
        let hint = (world
            .screen()
            .descendants(Target::key("new-session.hints"))
            .into_iter())
        .find(|n| n.name.as_deref().is_some_and(|name| name.ends_with(says)))
        .and_then(|n| n.key)
        .expect("the footer names it");
        world.gesture(|app| app.click(Target::key(hint)));
    };
    let mut world = busy_desktop(&[]);
    open_dialog(&mut world);
    footer(&mut world, "note");
    assert_eq!(title(&world), "New note");
    world.gesture(|app| app.press("alt+1"));
    assert_eq!(title(&world), "New agent");

    type_path(&mut world, "/srv/app");
    footer(&mut world, "terminal here");
    let spawned = spawns(&world).pop().expect("the press started a terminal");
    assert_eq!(spawned["agent"], "shell");
    assert_eq!(spawned["cwd"], "/srv/app");
}

#[test]
fn the_launcher_opens_on_the_side_its_setting_puts_first() {
    let mut world = launcher_listing("chats_first");
    assert_eq!(runs(&world), [on("Chat"), off("CLI")]);
    world.gesture(|app| app.press("alt+c"));
    let spawned = launch_typed(&mut world, "/srv/app");
    assert_eq!(spawned["agent"], "claude");
    assert_eq!(spawned["kind"], "terminal");

    open_dialog(&mut world);
    assert_eq!(runs(&world), [on("Chat"), off("CLI")]);
}

#[test]
fn an_open_launcher_follows_the_harness_new_chats_start_on_until_one_is_picked() {
    let mut world = launcher_listing("chats_first");
    let start_on = |world: &mut World, harness: &str| {
        let settings = [
            ("launcher_lists", "chats_first"),
            ("new_chat_harness", harness),
        ];
        world.daemon.emit(SettingsUpdatedMessage {
            settings: Some(settings.map(|(k, v)| (k.into(), v.into())).into()),
            ..SettingsUpdatedMessage::new()
        });
        world.settle();
    };
    start_on(&mut world, "codex");
    assert_eq!(chosen(&world), "Codex");
    world.gesture(|app| app.press("alt+3"));
    start_on(&mut world, "claude");
    assert_eq!(chosen(&world), "OpenCode");
}

#[test]
fn a_launcher_set_to_one_side_shows_no_switch_and_alt_c_does_nothing() {
    for (lists, names, kind) in [
        ("clis", &["Claude Code", "Codex"][..], "terminal"),
        ("chats", &["Claude Code", "Codex", "OpenCode"][..], "chat"),
    ] {
        let mut world = launcher_listing(lists);
        assert!(runs(&world).is_empty(), "{lists}");
        world.gesture(|app| app.press("alt+c"));
        assert_eq!(agent_names(&world), names, "{lists}");
        world.gesture(|app| app.press("alt+2"));
        let spawned = launch_typed(&mut world, "/srv/app");
        assert_eq!(spawned["agent"], "codex");
        assert_eq!(spawned["kind"], kind);
    }
}

#[test]
fn a_launcher_set_to_chats_lists_the_clis_while_no_harness_runs_in_a_chat() {
    let mut world = busy_desktop_with(&[], &[("launcher_lists", "chats")]);
    open_dialog(&mut world);
    assert!(runs(&world).is_empty());
    assert_eq!(agent_names(&world), ["Claude Code", "Codex"]);
    let spawned = launch_typed(&mut world, "/srv/app");
    assert_eq!(spawned["agent"], "claude");
    assert_eq!(spawned["kind"], "terminal");
}

/// Chats on, where Codex and Claude Code can ask first in a chat and OpenCode never does.
fn chats_that_ask() -> Vec<Harness> {
    let mut listed = chats_on();
    for h in &mut listed {
        if let Some(chat) = h.chat.as_mut() {
            chat.options.yolo = h.id != "opencode";
        }
    }
    listed
}

#[test]
fn a_chat_starts_with_the_yolo_choice_the_launcher_shows() {
    let mut world = busy_desktop_with(&[], &[("launcher_lists", "chats")]);
    push_harnesses(&mut world, chats_that_ask());
    open_dialog(&mut world);
    assert!(!yolo(&world).is("checked"));
    assert_eq!(launch_typed(&mut world, "/srv/app")["yolo_mode"], false);

    open_dialog(&mut world);
    world.gesture(|app| app.press("alt+q"));
    assert!(yolo(&world).is("checked"));
    assert_eq!(launch_typed(&mut world, "/srv/app")["yolo_mode"], true);
}

#[test]
fn alt_q_leaves_the_yolo_choice_alone_while_the_launcher_writes_a_note() {
    let mut world = busy_desktop(&[]);
    open_dialog(&mut world);
    world.gesture(|app| app.press("alt+n"));
    world.gesture(|app| app.press("alt+q"));
    assert!(saved(&world, "new_session_yolo_local").is_empty());
}

#[test]
fn a_chat_that_never_asks_shows_yolo_on_and_locked_and_its_launch_says_nothing_of_it() {
    let mut world = busy_desktop_with(&[], &[("launcher_lists", "chats")]);
    push_harnesses(&mut world, chats_that_ask());
    open_dialog(&mut world);
    world.gesture(|app| app.press("alt+3"));
    assert!(yolo(&world).is("checked") && yolo(&world).is("disabled"));
    assert_eq!(
        yolo(&world).description.as_deref(),
        Some("OpenCode always runs everything without asking.")
    );
    world.gesture(|app| app.press("alt+q"));
    let spawned = launch_typed(&mut world, "/srv/app");
    assert!(spawned.get("yolo_mode").is_none_or(Value::is_null));
    assert!(saved(&world, "new_session_yolo_local").is_empty());
}

/// Each harness entry's name with the name of the mark drawn before it.
fn marks(world: &World) -> Vec<(String, String)> {
    (world.screen().all(Target::role("radio-button")).into_iter())
        .filter_map(|n| {
            let key = n.key.filter(|k| k.starts_with("new-session.agent."))?;
            let mark = (world.runtime().elements().into_iter())
                .find(|e| e.key.as_deref() == Some(format!("{key}.mark").as_str()))
                .and_then(|e| e.test_id);
            Some((n.name.unwrap_or_default(), mark.unwrap_or_default()))
        })
        .collect()
}

#[test]
fn every_harness_the_launcher_lists_leads_with_its_mark() {
    let mut world = busy_desktop_with(&[], &[]);
    world.daemon.on("harness_logo", |r| {
        let corner = if r["hash"] == "c1a0de" { 2 } else { 6 };
        message(attn_protocol::HarnessLogoResultMessage {
            success: true,
            logo: Some(attn_protocol::HarnessLogo {
                view: 24.0,
                body: format!(r#"<path fill="currentColor" d="M{corner} 4h12v12H{corner}Z"/>"#),
            }),
            ..attn_protocol::HarnessLogoResultMessage::new()
        })
    });
    let with_logos = |mut listed: Vec<Harness>| {
        for h in &mut listed {
            h.logo = match h.id.as_str() {
                "claude" => Some("c1a0de".into()),
                "codex" => Some("c0dec5".into()),
                _ => None,
            };
        }
        listed.push(harness_item("sample", "Sample", "installed", false));
        listed
    };
    push_harnesses(&mut world, with_logos(chats_on()));
    open_dialog(&mut world);
    let named: Vec<(String, String)> = [
        ("Claude Code", "harness-logo-c1a0de"),
        ("Codex", "harness-logo-c0dec5"),
        ("Sample", "harness-other"),
    ]
    .map(|(name, mark)| (name.to_owned(), mark.to_owned()))
    .into();
    assert_eq!(
        marks(&world),
        named,
        "a harness shows its own logo or, without one, the generic mark"
    );
    rest(&mut world);
}

#[test]
fn a_chat_opens_on_the_new_chat_default_takes_its_model_and_a_pick_there_changes_no_setting() {
    let mut world = busy_desktop_with(
        &[],
        &[
            ("launcher_lists", "chats_first"),
            ("new_chat_harness", "codex"),
        ],
    );
    push_harnesses(&mut world, chats_on());
    open_dialog(&mut world);
    assert_eq!(chosen(&world), "Codex");
    let spawned = launch_typed(&mut world, "/srv/app");
    assert_eq!(
        spawned["agent"], "",
        "a chat on the default names no harness, so the daemon fills in its model and effort"
    );
    assert_eq!(spawned["kind"], "chat");

    open_dialog(&mut world);
    world.gesture(|app| app.press("alt+1"));
    assert_eq!(launch_typed(&mut world, "/srv/app")["agent"], "claude");
    assert_eq!(saved(&world, "new_session_agent"), Vec::<String>::new());
    assert_eq!(saved(&world, "new_chat_harness"), Vec::<String>::new());

    open_dialog(&mut world);
    assert_eq!(chosen(&world), "Codex");
    rest(&mut world);
}

#[test]
fn remembers_the_agent_the_user_picks_for_the_next_launcher() {
    let mut world = busy_desktop(&[]);
    open_dialog(&mut world);

    world.gesture(|app| app.click(Target::key("new-session.agent.codex")));
    assert_eq!(chosen(&world), "Codex");
    assert_eq!(saved(&world, "new_session_agent"), ["codex"]);
    press(&mut world, Key::Escape);
    open_dialog(&mut world);

    assert_eq!(chosen(&world), "Codex");
    rest(&mut world);
}

#[test]
fn alt_and_a_digit_switch_agents_but_never_to_one_that_is_not_there() {
    let mut world = busy_desktop_with(&[], &[("new_session_agent", "codex")]);
    push_harnesses(
        &mut world,
        vec![
            harness_item("claude", "Claude Code", "missing", true),
            harness_item("codex", "Codex", "installed", true),
        ],
    );
    open_dialog(&mut world);
    assert_eq!(chosen(&world), "Codex");

    world.gesture(|app| app.press("alt+1"));
    assert_eq!(chosen(&world), "Codex");
    world.gesture(|app| app.press("alt+2"));
    assert_eq!(chosen(&world), "Codex");
    world.gesture(|app| app.press("alt+t"));
    assert_eq!(chosen(&world), "");
    assert_eq!(title(&world), "New terminal");
    world.gesture(|app| app.press("alt+2"));
    assert_eq!(chosen(&world), "Codex");
    assert!(
        saved(&world, "new_session_agent")
            .iter()
            .all(|a| a == "codex")
    );
    assert_eq!(field_text(&world, "new-session"), "");
    rest(&mut world);
}

#[test]
fn yolo_turns_on_with_alt_q_or_a_click_is_remembered_and_launches_with_it() {
    let mut world = busy_desktop_with(&[], &[]);
    open_dialog(&mut world);
    assert!(!yolo(&world).is("checked"));
    assert_eq!(
        yolo(&world).description.as_deref(),
        Some("Asks before it runs commands.")
    );

    world.gesture(|app| app.press("alt+q"));
    assert!(yolo(&world).is("checked"));
    world.gesture(|app| app.click(Target::key("new-session.yolo")));
    assert!(!yolo(&world).is("checked"));
    world.gesture(|app| app.click(Target::key("new-session.yolo")));
    assert_eq!(
        saved(&world, "new_session_yolo_local"),
        ["true", "false", "true"]
    );
    press(&mut world, Key::Escape);
    open_dialog(&mut world);
    assert!(yolo(&world).is("checked"));

    let spawned = launch_typed(&mut world, "/srv/app");
    assert_eq!(spawned["yolo_mode"], true);
    rest(&mut world);
}

#[test]
fn yolo_stays_off_for_an_agent_that_does_not_support_it_whatever_was_remembered() {
    let mut world = busy_desktop_with(&[], &[("new_session_yolo_local", "true")]);
    push_harnesses(
        &mut world,
        vec![
            harness_item("claude", "Claude Code", "installed", false),
            harness_item("codex", "Codex", "installed", true),
        ],
    );
    open_dialog(&mut world);
    assert!(yolo(&world).is("disabled"));
    assert!(!yolo(&world).is("checked"));
    assert_eq!(
        yolo(&world).description.as_deref(),
        Some("Claude Code has no YOLO mode.")
    );

    world.gesture(|app| app.press("alt+q"));
    let spawned = launch_typed(&mut world, "/srv/app");

    assert!(saved(&world, "new_session_yolo_local").is_empty());
    assert!(spawned.get("yolo_mode").is_none());
    rest(&mut world);
}

#[test]
fn a_harness_being_checked_stays_selectable_then_leaves_nothing_chosen_once_it_turns_out_missing() {
    let mut world = busy_desktop_with(&[], &[]);
    push_harnesses(
        &mut world,
        vec![
            harness_item("claude", "Claude Code", "checking", true),
            harness_item("codex", "Codex", "installed", true),
        ],
    );
    open_dialog(&mut world);
    let claude = world.screen().get(Target::key("new-session.agent.claude"));
    assert!(!claude.is("disabled"));
    assert!(claude.is("checked"));
    assert_eq!(
        claude.description.as_deref(),
        Some("Checking for Claude Code on this machine")
    );
    assert!(
        world
            .screen()
            .find(Target::key("new-session.agent.claude.checking"))
            .is_some()
    );

    push_harnesses(
        &mut world,
        vec![
            harness_item("claude", "Claude Code", "missing", true),
            harness_item("codex", "Codex", "installed", true),
        ],
    );

    let claude = world.screen().get(Target::key("new-session.agent.claude"));
    assert!(claude.is("disabled"));
    assert_eq!(
        claude.description.as_deref(),
        Some("Claude Code is not available on this machine")
    );
    assert_eq!(chosen(&world), "");

    let [x, y, w, h] = world
        .screen()
        .bounds(Target::key("new-session.agent.claude"))
        .unwrap();
    world.gesture(|app| app.move_to((x + w / 2.0, y + h / 2.0)));
    world.advance(Duration::from_secs(2));
    assert!(
        world
            .screen()
            .find(Target::role("tooltip").name("Claude Code is not available on this machine"))
            .is_some(),
        "the missing harness says why under the pointer:\n{}",
        world.screen()
    );
    world.gesture(|app| app.click(Target::key("new-session.agent.claude")));
    world.settle();
    assert_eq!(chosen(&world), "", "a press picks the missing harness");
    rest(&mut world);
}

const REPO: &str = "/src/repo";

fn worktree(branch: &str) -> Worktree {
    Worktree {
        branch: branch.into(),
        path: format!("{REPO}--{branch}"),
        main_repo: REPO.into(),
        ..Worktree::default()
    }
}

fn repo_info(branches: &[&str]) -> Value {
    message(GetRepoInfoResultMessage {
        success: true,
        info: Some(RepoInfo {
            repo: REPO.into(),
            current_branch: "main".into(),
            default_branch: "origin/main".into(),
            current_commit_hash: "0123456789abcdef".into(),
            current_commit_time: "2026-11-01T10:00:00Z".into(),
            worktrees: branches.iter().map(|b| worktree(b)).collect(),
        }),
        ..GetRepoInfoResultMessage::new()
    })
}

/// The daemon's inspection: paths under `/src/repo` are in the repository there.
fn in_repo(request: &Request) -> Value {
    let path = request["path"].as_str().unwrap().to_owned();
    let root = path.starts_with(REPO).then(|| REPO.to_owned());
    message(InspectPathResultMessage {
        success: true,
        inspection: Some(PathInspection {
            exists: true,
            is_directory: true,
            input_path: path.clone(),
            resolved_path: path,
            repo_root: root,
            home_path: Some(HOME.into()),
        }),
        ..InspectPathResultMessage::new()
    })
}

fn arrangement(current: &str, desktops: Vec<Desktop>) -> ProfileArrangementChangedMessage {
    ProfileArrangementChangedMessage {
        profile: Profile {
            id: "work".into(),
            name: "Work".into(),
            current_desktop_id: current.into(),
            ..Profile::default()
        },
        desktops,
        ..ProfileArrangementChangedMessage::new()
    }
}

/// Desktop 2 is empty and shown; Desktop 1 holds an agent.
fn empty_desktop() -> World {
    let mut state = initial(
        vec![
            desktop("d2", "Desktop 2", vec![]),
            desktop("d1", "Desktop 1", vec![pane("d1", "p1")]),
        ],
        &[],
    );
    state.desktops.as_mut().unwrap().reverse();
    state.profiles.as_mut().unwrap()[0].current_desktop_id = "d2".into();
    let mut world = World::start(daemon(state, &[]));
    world.open_desktop();
    world.daemon.on("inspect_path", in_repo);
    world
        .daemon
        .on("get_repo_info", |_| repo_info(&["feature"]));
    world
}

fn launcher_field(world: &World) -> Option<Node> {
    world.screen().find(Target::key("launcher.path.field"))
}

fn launcher_focused(world: &World) -> bool {
    launcher_field(world).is_some_and(|n| n.is("focused"))
}

fn both_desktops(d1: Vec<DesktopPane>, d2: Vec<DesktopPane>) -> Vec<Desktop> {
    vec![
        desktop("d1", "Desktop 1", d1),
        desktop("d2", "Desktop 2", d2),
    ]
}

#[test]
fn the_launcher_returns_when_the_last_pane_leaves_and_goes_when_one_arrives() {
    let mut world = busy_desktop(&[]);
    assert!(world.screen().find(Target::key("launcher")).is_none());

    world.daemon.emit(arrangement(
        "d1",
        both_desktops(vec![], vec![pane("d2", "p1")]),
    ));
    world.settle();
    assert_eq!(
        world
            .screen()
            .get(Target::key("launcher.title"))
            .name
            .as_deref(),
        Some("New agent on Desktop 1")
    );
    assert!(launcher_focused(&world));

    world.daemon.emit(arrangement(
        "d2",
        both_desktops(vec![], vec![pane("d2", "p1")]),
    ));
    world.settle();
    assert!(world.screen().find(Target::key("launcher")).is_none());

    world.daemon.emit(arrangement(
        "d1",
        both_desktops(vec![pane("d1", "p1")], vec![]),
    ));
    world.settle();
    assert!(world.screen().find(Target::key("launcher")).is_none());
    rest(&mut world);
}

#[test]
fn a_pick_answered_after_the_user_left_still_starts_on_the_launchers_desktop() {
    let mut world = empty_desktop();
    let inspections = hold(&world, "inspect_path");
    type_path(&mut world, "/tmp/plain");
    press(&mut world, Key::Enter);
    world.daemon.emit(arrangement(
        "d1",
        both_desktops(vec![pane("d1", "p1")], vec![]),
    ));
    world.settle();

    let request = inspections.lock().unwrap().remove(0);
    world.daemon.reply_to(&request, folder(&request));
    world.settle();

    let spawned = spawns(&world);
    assert_eq!(spawned.len(), 1);
    assert_eq!(spawned[0]["placement"]["desktop_id"], "d2");
    assert!(world.screen().find(Target::key("launcher")).is_none());
    rest(&mut world);
}

#[test]
fn enter_opens_a_typed_folder_rather_than_its_first_child_and_a_click_opens_the_child() {
    let mut world = busy_desktop(&[]);
    world.daemon.on("browse_directory", |_| {
        listing("/tmp/project/", &[".claude", "src"])
    });
    open_dialog(&mut world);

    type_path(&mut world, "/tmp/project/");
    assert_eq!(row_names(&world, "new-session"), [".claude/", "src/"]);
    press(&mut world, Key::Enter);

    assert_eq!(sent(&world, "inspect_path", "path"), ["/tmp/project"]);
    assert_eq!(spawns(&world)[0]["cwd"], "/tmp/project");
    assert_eq!(spawns(&world)[0]["agent"], "claude");

    open_dialog(&mut world);
    type_path(&mut world, "/tmp/project/");
    world.gesture(|app| app.click(Target::key("new-session.row.1")));
    assert_eq!(spawns(&world)[1]["cwd"], "/tmp/project/src");
    rest(&mut world);
}

#[test]
fn a_launch_lost_to_a_daemon_restart_brings_the_launcher_back() {
    let mut world = empty_desktop();
    let _spawned = hold(&world, "spawn_session");
    type_path(&mut world, "/tmp/plain");
    press(&mut world, Key::Enter);
    assert!(launcher_field(&world).is_none());

    world.reconnect();

    assert!(launcher_focused(&world), "{}", world.screen());
    rest(&mut world);
}

#[test]
fn an_agent_started_from_home_comes_forward_when_its_tile_is_placed_and_a_failed_launch_says_why_there_alone()
 {
    let mut world = World::start(daemon(
        initial(
            vec![desktop("d1", "Desktop 1", vec![pane("d1", "p1")])],
            &[],
        ),
        &[],
    ));
    let spawned = hold(&world, "spawn_session");
    open_dialog(&mut world);
    type_path(&mut world, "/tmp/plain");
    press(&mut world, Key::Enter);

    let request = spawned.lock().unwrap().remove(0);
    let id = request["id"].as_str().unwrap().to_owned();
    let started = DesktopPane {
        session_id: id.clone(),
        ..pane("d1", "p-new")
    };
    let launching = |state: &str| Session {
        id: id.clone(),
        label: "plain".into(),
        agent: "claude".into(),
        directory: "/tmp/plain".into(),
        state: "launching".into(),
        profile_id: "work".into(),
        launch: Some(SessionLaunch {
            steps: vec![LaunchStep {
                kind: "harness".into(),
                label: "Check Claude Code".into(),
                state: state.into(),
                error: (state == "failed").then(|| "claude: command not found".into()),
                ..LaunchStep::default()
            }],
            ..SessionLaunch::default()
        }),
        ..Session::default()
    };
    world.daemon.emit(SessionRegisteredMessage {
        session: launching("running"),
        ..SessionRegisteredMessage::new()
    });
    world.daemon.emit(arrangement(
        "d1",
        vec![desktop("d1", "Desktop 1", vec![pane("d1", "p1"), started])],
    ));
    world.settle();

    let window = world
        .automate("state", serde_json::json!({"of": "window"}))
        .unwrap();
    assert_eq!(
        window["view"], "Desktop",
        "before any spawn_result: {window}"
    );
    assert_eq!(window["keyboard"]["pane"], "p-new", "{window}");

    world.daemon.emit(SessionStateChangedMessage {
        session: launching("failed"),
        ..SessionStateChangedMessage::new()
    });
    world.daemon.reply_to(
        &request,
        SpawnResultMessage {
            id: id.clone(),
            success: false,
            error: Some("claude: command not found".into()),
            ..SpawnResultMessage::new()
        },
    );
    world.settle();
    let window = world
        .automate("state", serde_json::json!({"of": "window"}))
        .unwrap();
    assert_eq!(
        window["notice"],
        serde_json::Value::Null,
        "the failed step shows on the tile alone: {window}"
    );
    rest(&mut world);
}

#[test]
fn a_screen_reader_hears_the_harness_and_yolo_the_option_keys_choose() {
    let mut world = busy_desktop_with(&[], &[]);
    open_dialog(&mut world);
    let said = |world: &World| world.screen().announced().unwrap_or_default();

    world.gesture(|app| app.press("alt+q"));
    assert_eq!(said(&world), "YOLO on");
    world.gesture(|app| app.press("alt+2"));
    assert_eq!(said(&world), "Codex");
    world.gesture(|app| app.press("alt+t"));
    assert_eq!(said(&world), "Terminal");
    world.gesture(|app| app.press("alt+q"));
    assert_eq!(said(&world), "Terminal has no YOLO mode.");
    world.gesture(|app| app.press("alt+1"));
    world.gesture(|app| app.press("alt+q"));
    assert_eq!(said(&world), "YOLO off");
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("new-session.path.field")
    );
    rest(&mut world);
}

#[test]
fn the_harness_toggle_takes_no_tab_stop_and_alt_with_its_letter_chooses() {
    let mut world = busy_desktop(&[]);
    open_dialog(&mut world);
    let segments: Vec<_> = world
        .runtime()
        .elements()
        .into_iter()
        .filter(|e| {
            e.key
                .as_deref()
                .is_some_and(|k| k.starts_with("new-session.agent.") && !k.ends_with(".keys"))
        })
        .collect();
    assert!(!segments.is_empty(), "the toggle shows its harnesses");
    for segment in &segments {
        assert!(
            !segment.focusable,
            "{:?} takes a Tab stop: Tab in the picker completes the path",
            segment.key
        );
    }
    let ev = key_event(&rune::Chord::parse("alt+2").unwrap());
    world.gesture(|app| app.key(ev));
    assert_eq!(
        chosen(&world),
        "Codex",
        "Alt and a harness's number choose it"
    );
}
