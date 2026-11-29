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
        installation: installation.into(),
        offered: true,
        options: attn_protocol::HarnessOptions {
            yolo,
            ..attn_protocol::HarnessOptions::default()
        },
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

/// The highlighted row, as a screen reader hears it from the focused field.
fn highlighted(world: &World, which: &str) -> Option<String> {
    let screen = world.screen();
    let shown = screen
        .all(Target::role("list-box-option"))
        .into_iter()
        .filter(|n| {
            n.key
                .as_deref()
                .is_some_and(|k| k.starts_with(&format!("{which}.row.")))
        })
        .find(|n| n.is("selected"));
    assert_eq!(
        screen.active_option(),
        shown,
        "the field names the highlighted row"
    );
    shown.and_then(|n| n.description.or(n.name))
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

#[test]
fn the_picker_asks_for_this_machines_recents_and_opens_the_top_one_on_a_bare_enter() {
    let mut world = busy_desktop(&["/home/me/src/attn", "/home/me/src/rune"]);
    open_dialog(&mut world);

    let asked = world.daemon.sent_of("get_recent_locations");
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["home_only"], true);
    assert!(shows_row(&world, "attn", "~/src/attn"));
    assert_eq!(
        highlighted(&world, "new-session").as_deref(),
        Some("~/src/attn")
    );

    press(&mut world, Key::Enter);

    let spawned = spawns(&world);
    assert_eq!(spawned.len(), 1);
    assert_eq!(spawned[0]["cwd"], "/home/me/src/attn");
    assert_eq!(spawned[0]["agent"], "claude");
    assert!(spawned[0].get("label").is_none());
    assert_eq!(spawned[0]["placement"]["desktop_id"], "d1");
    assert_eq!(spawned[0]["placement"]["anchor_pane_id"], "p1");
    assert_eq!(spawned[0]["placement"]["direction"], "vertical");
    assert_eq!(spawned[0]["spawned_from"], "s-p1");
    assert!(spawned[0].get("yolo_mode").is_none());
    assert!(!dialog_open(&world));
    rest(&mut world);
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

fn shows_row(world: &World, name: &str, path: &str) -> bool {
    world
        .screen()
        .all(Target::role("list-box-option").name(name))
        .iter()
        .any(|n| n.description.as_deref() == Some(path))
}

#[test]
fn escape_closes_the_picker_while_the_highlight_is_the_automatic_one() {
    let mut world = busy_desktop(&["/home/me/src/attn"]);
    open_dialog(&mut world);
    assert!(highlighted(&world, "new-session").is_some());

    press(&mut world, Key::Escape);

    assert!(!dialog_open(&world));
    assert!(world.daemon.sent_of("inspect_path").is_empty());
    rest(&mut world);
}

#[test]
fn typing_drops_the_automatic_highlight_so_enter_opens_the_typed_path() {
    let mut world = busy_desktop(&["/home/me/src/attn"]);
    open_dialog(&mut world);

    type_path(&mut world, "/tmp/elsewhere");
    assert_eq!(highlighted(&world, "new-session"), None);
    press(&mut world, Key::Enter);

    assert_eq!(sent(&world, "inspect_path", "path"), ["/tmp/elsewhere"]);
    assert_eq!(spawns(&world)[0]["cwd"], "/tmp/elsewhere");
    rest(&mut world);
}

#[test]
fn a_folder_ending_in_a_slash_lists_its_folders_and_a_click_launches_one() {
    let mut world = busy_desktop(&[]);
    world.daemon.on("browse_directory", |r| {
        listing(r["input_path"].as_str().unwrap(), &["alpha", "beta"])
    });
    open_dialog(&mut world);

    type_path(&mut world, "/srv/");
    assert_eq!(row_names(&world, "new-session"), ["alpha/", "beta/"]);

    world.gesture(|app| app.click(Target::key("new-session.row.1")));

    assert_eq!(spawns(&world)[0]["cwd"], "/srv/beta");
    rest(&mut world);
}

#[test]
fn says_when_nothing_matches_a_typed_path() {
    let mut world = busy_desktop(&[]);
    open_dialog(&mut world);

    type_path(&mut world, "/nowhere/x");

    assert_eq!(
        world
            .screen()
            .get(Target::key("new-session.empty"))
            .name
            .as_deref(),
        Some("No folders match. Enter uses the path as typed.")
    );
    rest(&mut world);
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
fn a_missing_directory_says_so_and_launches_nothing() {
    let mut world = busy_desktop(&[]);
    world.daemon.on("inspect_path", |r| {
        message(InspectPathResultMessage {
            success: true,
            inspection: Some(PathInspection {
                exists: false,
                input_path: r["path"].as_str().unwrap().into(),
                ..PathInspection::default()
            }),
            ..InspectPathResultMessage::new()
        })
    });
    open_dialog(&mut world);

    type_path(&mut world, "/gone");
    press(&mut world, Key::Enter);

    assert_eq!(
        world
            .screen()
            .get(Target::key("new-session.error"))
            .name
            .as_deref(),
        Some("Directory not found: /gone")
    );
    assert!(spawns(&world).is_empty());
    assert!(dialog_open(&world));
    rest(&mut world);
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
            ("Terminal".into(), false, false),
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
fn offers_the_agents_the_daemon_advertises_and_chooses_none_when_the_last_pick_is_missing() {
    let mut world = busy_desktop_with(&[], &[]);
    push_harnesses(
        &mut world,
        vec![
            harness_item("claude", "Claude Code", "missing", true),
            harness_item("codex", "Codex", "installed", true),
            harness_item("gemini-cli", "Gemini Cli", "installed", false),
            harness_item("plug", "Plug", "installed", false),
        ],
    );
    open_dialog(&mut world);

    assert_eq!(
        agents(&world),
        [
            ("Terminal".into(), false, false),
            ("Claude Code".into(), false, true),
            ("Codex".into(), false, false),
            ("Gemini Cli".into(), false, false),
            ("Plug".into(), false, false),
        ]
    );
    assert_eq!(
        world
            .screen()
            .get(Target::key("new-session.agent.claude"))
            .description
            .as_deref(),
        Some("Claude Code is not available on this machine")
    );
    rest(&mut world);
}

#[test]
fn each_harness_and_yolo_shows_its_keys_as_keycaps() {
    let mut world = busy_desktop_with(&[], &[]);
    open_dialog(&mut world);

    let caps = |world: &World, key: &str| {
        world
            .screen()
            .get(Target::key(key))
            .name
            .unwrap_or_default()
    };
    let spoken = |spec: &str| {
        rune::Chord::parse(spec)
            .unwrap()
            .label_on(attn_testkit::platform())
    };
    for (key, spec) in [
        ("new-session.agent.shell.keys", "alt+t"),
        ("new-session.agent.claude.keys", "alt+1"),
        ("new-session.agent.codex.keys", "alt+2"),
        ("new-session.yolo.keys", "alt+q"),
    ] {
        assert_eq!(caps(&world, key), spoken(spec), "{key}");
    }
    rest(&mut world);
}

#[test]
fn many_harnesses_wrap_inside_a_760_wide_dialog() {
    let mut world = busy_desktop(&[]);
    push_harnesses(
        &mut world,
        [
            ("claude", "Claude Code"),
            ("codex", "Codex"),
            ("opencode", "OpenCode"),
            ("gemini-cli", "Gemini CLI"),
            ("plug", "Plug"),
            ("snipe", "Snipe"),
            ("pi", "Pi"),
            ("amp", "Amp"),
        ]
        .into_iter()
        .map(|(id, name)| harness_item(id, name, "installed", false))
        .collect(),
    );
    open_dialog(&mut world);

    let screen = world.screen();
    let [dialog_x, _, dialog_w, _] = screen.bounds(Target::key("new-session")).unwrap();
    assert_eq!(dialog_w, 760.0, "the dialog is 760 wide");
    let options: Vec<_> = screen
        .all(Target::role("radio-button"))
        .into_iter()
        .filter_map(|n| n.key.filter(|k| k.starts_with("new-session.agent.")))
        .collect();
    assert_eq!(options.len(), 9, "{options:?}");
    for key in options {
        let [x, _, w, _] = screen.bounds(Target::key(key.clone())).unwrap();
        assert!(
            x + w <= dialog_x + dialog_w,
            "{key} ends at {} past the dialog's {}",
            x + w,
            dialog_x + dialog_w
        );
    }
    rest(&mut world);
}

#[test]
fn a_plugin_display_name_is_shown_on_its_stored_harness_control() {
    let mut world = busy_desktop_with(&[], &[]);
    let mut listed = attn_testkit::built_in_harnesses();
    listed.push(harness_item("snipe", "Xirp Agent", "installed", false));
    push_harnesses(&mut world, listed);
    open_dialog(&mut world);
    assert!(agent_names(&world).contains(&"Xirp Agent".into()));
    let _ = world.screen().get(Target::key("new-session.agent.snipe"));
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
    assert_eq!(
        agent_names(&world),
        ["Terminal", "Claude Code", "Codex", "Interactive"]
    );

    world.gesture(|app| app.press("alt+3"));
    assert_eq!(chosen(&world), "Interactive");
    let spawned = launch_typed(&mut world, "/srv/app");

    assert_eq!(spawned["agent"], "interactive");
    rest(&mut world);
}

#[test]
fn remembers_the_agent_the_user_picks_for_the_next_picker() {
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
    assert_eq!(chosen(&world), "Terminal");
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
fn terminal_on_alt_t_launches_a_shell_without_a_label_or_becoming_the_saved_agent() {
    let mut world = busy_desktop(&[]);
    open_dialog(&mut world);

    world.gesture(|app| app.press("alt+t"));
    let spawned = launch_typed(&mut world, "/srv/app");

    assert_eq!(spawned["agent"], "shell");
    assert!(spawned.get("label").is_none_or(|l| l.is_null() || l == ""));
    assert!(saved(&world, "new_session_agent").is_empty());
    rest(&mut world);
}

#[test]
fn yolo_turns_on_with_alt_q_or_a_click_is_remembered_and_launches_with_it() {
    let mut world = busy_desktop_with(&[], &[]);
    open_dialog(&mut world);
    assert!(!yolo(&world).is("checked"));
    assert_eq!(
        yolo(&world).description.as_deref(),
        Some("Run the agent without asking for permission")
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
        Some("Claude Code does not support yolo mode")
    );

    world.gesture(|app| app.press("alt+q"));
    let spawned = launch_typed(&mut world, "/srv/app");

    assert!(saved(&world, "new_session_yolo_local").is_empty());
    assert!(spawned.get("yolo_mode").is_none());
    rest(&mut world);
}

#[test]
fn agent_shortcuts_wait_for_the_harness_order() {
    let daemon = daemon(initial(busy(), &[]), &[]).without_harness_catalog();
    let mut world = World::start(daemon);
    world.open_desktop();
    open_dialog(&mut world);
    assert_eq!(
        world
            .screen()
            .get(Target::key("new-session.agents.loading"))
            .name
            .as_deref(),
        Some("Loading harnesses…")
    );
    assert_eq!(agent_names(&world), ["Terminal"]);
    world.gesture(|app| app.press("alt+1"));
    assert_eq!(chosen(&world), "");

    push_harnesses(
        &mut world,
        vec![
            harness_item("plug", "Plug", "installed", false),
            harness_item("claude", "Claude Code", "installed", true),
            harness_item("codex", "Codex", "installed", true),
        ],
    );
    world.gesture(|app| app.press("alt+1"));

    assert_eq!(
        agent_names(&world),
        ["Terminal", "Plug", "Claude Code", "Codex"]
    );
    assert_eq!(chosen(&world), "Plug");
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
fn an_empty_desktop_offers_the_launcher_focused() {
    let mut world = empty_desktop();

    assert_eq!(
        world
            .screen()
            .get(Target::key("launcher.title"))
            .name
            .as_deref(),
        Some("New agent on Desktop 2")
    );
    assert!(launcher_focused(&world));
    assert!(
        world
            .screen()
            .find(Target::key("launcher.agents"))
            .is_some()
    );
    assert!(!dialog_open(&world));
    rest(&mut world);
}

#[test]
fn the_launcher_starts_on_its_desktop_and_gives_way_to_the_new_pane() {
    let mut world = empty_desktop();
    let spawned = hold(&world, "spawn_session");
    type_path(&mut world, "/tmp/plain");
    press(&mut world, Key::Enter);

    let request = spawned.lock().unwrap().remove(0);
    assert_eq!(request["placement"]["desktop_id"], "d2");
    assert!(
        request["placement"]
            .get("anchor_pane_id")
            .is_none_or(Value::is_null)
    );
    world.daemon.emit(ProfileArrangementChangedMessage {
        request_id: request["id"].as_str().map(str::to_owned),
        ..arrangement(
            "d2",
            both_desktops(vec![pane("d1", "p1")], vec![pane("d2", "p-new")]),
        )
    });
    world.daemon.reply_to(&request, placed(&request));
    world.settle();

    assert!(world.screen().find(Target::key("launcher")).is_none());
    assert!(
        world.screen().find(Target::key("notice")).is_none(),
        "{}",
        world.screen()
    );
    rest(&mut world);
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
fn new_session_on_an_empty_desktop_focuses_its_launcher_instead_of_the_dialog() {
    let mut world = empty_desktop();
    press_action(&mut world, &Action::UiCommandPalette);
    assert!(!launcher_focused(&world));
    press(&mut world, Key::Escape);
    assert!(launcher_focused(&world));

    for close in [Some(Key::Escape), None] {
        press_action(&mut world, &Action::FileOpen);
        assert!(!launcher_focused(&world));
        match close {
            Some(key) => press(&mut world, key),
            None => press_action(&mut world, &Action::FileOpen),
        }
        assert!(launcher_focused(&world));
    }

    world.gesture(|app| app.click(Target::key("launcher.agent.shell")));
    press_action(&mut world, &Action::SessionNew);

    assert!(!dialog_open(&world));
    assert!(launcher_focused(&world));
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
fn hovering_a_row_changes_neither_the_path_nor_the_highlight() {
    let mut world = busy_desktop(&["/home/me/src/attn", "/home/me/src/rune"]);
    open_dialog(&mut world);

    world.gesture(|app| {
        let (x, y) = app
            .runtime
            .find("new-session.row.1")
            .expect("the row is laid out");
        app.runtime.pointer_move(x, y);
    });

    assert_eq!(
        highlighted(&world, "new-session").as_deref(),
        Some("~/src/attn")
    );
    assert_eq!(field_text(&world, "new-session"), "");
    rest(&mut world);
}

#[test]
fn enter_opens_a_typed_folder_rather_than_its_first_child() {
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
    rest(&mut world);
}

#[test]
fn recents_filter_by_a_home_or_absolute_path_without_rewriting_it_or_highlighting() {
    let mut world = busy_desktop(&["/home/me/src/attn", "/home/me/src/rune", "/opt/tool"]);
    open_dialog(&mut world);

    type_path(&mut world, "~/src/r");
    assert_eq!(row_names(&world, "new-session"), ["rune"]);
    assert_eq!(field_text(&world, "new-session"), "~/src/r");
    assert_eq!(highlighted(&world, "new-session"), None);

    world.gesture(|app| {
        app.press("mod+a");
        app.type_text("/home/me/src/a");
    });
    world.advance(Duration::from_millis(200));
    assert_eq!(row_names(&world, "new-session"), ["attn"]);
    assert_eq!(field_text(&world, "new-session"), "/home/me/src/a");
    assert_eq!(highlighted(&world, "new-session"), None);
    rest(&mut world);
}

#[test]
fn recents_remembered_from_the_last_picker_are_not_highlighted_until_the_daemon_answers_again() {
    let mut world = busy_desktop(&["/home/me/src/attn"]);
    open_dialog(&mut world);
    press(&mut world, Key::Escape);
    let asked = hold(&world, "get_recent_locations");
    open_dialog(&mut world);

    assert!(shows_row(&world, "attn", "~/src/attn"));
    assert_eq!(highlighted(&world, "new-session"), None);
    press(&mut world, Key::Enter);
    assert!(world.daemon.sent_of("inspect_path").is_empty());

    let request = asked.lock().unwrap().remove(0);
    world
        .daemon
        .reply_to(&request, recents(&["/home/me/src/attn"]));
    world.settle();
    assert_eq!(
        highlighted(&world, "new-session").as_deref(),
        Some("~/src/attn")
    );
    rest(&mut world);
}

#[test]
fn the_launcher_stays_off_home_where_new_session_opens_the_dialog() {
    let mut state = initial(vec![desktop("d2", "Desktop 2", vec![])], &[]);
    state.profiles.as_mut().unwrap()[0].current_desktop_id = "d2".into();
    let mut world = World::start(daemon(state, &[]));

    assert!(world.screen().find(Target::key("launcher")).is_none());
    press_action(&mut world, &Action::SessionNew);
    assert!(dialog_open(&world));
    press(&mut world, Key::Escape);

    world.open_desktop();
    assert!(launcher_focused(&world));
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
fn an_agent_started_with_the_picker_lands_without_ringing_its_tile() {
    let tree = |leaves: &[&str]| {
        attn_testkit::tree::row(leaves.iter().map(|l| attn_testkit::tree::pane(l))).to_string()
    };
    let d1 = Desktop {
        tree_json: tree(&["p1"]),
        ..desktop("d1", "Desktop 1", vec![pane("d1", "p1")])
    };
    let mut world = World::start(daemon(initial(vec![d1], &[]), &[]));
    world.open_desktop();
    let spawned = hold(&world, "spawn_session");
    open_dialog(&mut world);
    type_path(&mut world, "/tmp/plain");
    press(&mut world, Key::Enter);

    let request = spawned.lock().unwrap().remove(0);
    let started = DesktopPane {
        session_id: request["id"].as_str().unwrap().into(),
        ..pane("d1", "p-new")
    };
    world.daemon.emit(arrangement(
        "d1",
        vec![Desktop {
            tree_json: tree(&["p1", "p-new"]),
            active_pane_id: "p-new".into(),
            ..desktop("d1", "Desktop 1", vec![pane("d1", "p1"), started])
        }],
    ));
    world.daemon.reply_to(&request, placed(&request));
    world.settle();

    assert!(
        world.screen().find(Target::key("tile.p-new")).is_some(),
        "{}",
        world.screen()
    );
    assert_eq!(super::desktops::ringing(&world), Vec::<String>::new());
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
    world.daemon.emit(arrangement(
        "d1",
        vec![desktop("d1", "Desktop 1", vec![pane("d1", "p1"), started])],
    ));
    world.daemon.emit(SessionRegisteredMessage {
        session: launching("running"),
        ..SessionRegisteredMessage::new()
    });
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
fn an_agent_started_from_home_is_shown_holding_the_keyboard() {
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
    let started = DesktopPane {
        session_id: request["id"].as_str().unwrap().into(),
        ..pane("d1", "p-new")
    };
    world.daemon.emit(arrangement(
        "d1",
        vec![desktop("d1", "Desktop 1", vec![pane("d1", "p1"), started])],
    ));
    world.daemon.reply_to(&request, placed(&request));
    world.settle();

    let window = world
        .automate("state", serde_json::json!({"of": "window"}))
        .unwrap();
    assert_eq!(window["view"], "Desktop", "{window}");
    assert_eq!(window["keyboard"]["pane"], "p-new", "{window}");
    rest(&mut world);
}

#[test]
fn a_new_agent_lands_beside_the_tile_shown_alone_while_another_window_selects_another() {
    let two = |active: &str| Desktop {
        tree_json: attn_testkit::tree::row([
            attn_testkit::tree::pane("p1"),
            attn_testkit::tree::pane("p2"),
        ])
        .to_string(),
        active_pane_id: active.into(),
        ..desktop("d1", "Desktop 1", vec![pane("d1", "p1"), pane("d1", "p2")])
    };
    let mut world = World::start_sized(
        daemon(initial(vec![two("p1")], &[]), &["/home/me/src/attn"]),
        (1600.0, 900.0),
    );
    world.open_desktop();
    press_action(&mut world, &Action::TerminalToggleMaximize);
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: "work".into(),
            name: "Work".into(),
            current_desktop_id: "d1".into(),
            ..Profile::default()
        },
        desktops: vec![two("p2")],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();

    open_dialog(&mut world);
    press(&mut world, Key::Enter);
    let spawned = spawns(&world);
    assert_eq!(spawned.len(), 1);
    assert_eq!(spawned[0]["placement"]["anchor_pane_id"], "p1");
    assert_eq!(spawned[0]["spawned_from"], "s-p1");
}

#[test]
fn the_ghost_completion_follows_the_typed_text() {
    let mut world = busy_desktop(&[]);
    world
        .daemon
        .on("browse_directory", |_| listing("/srv/", &["alpha"]));
    open_dialog(&mut world);
    let field = world
        .screen()
        .bounds(Target::key("new-session.path.field"))
        .expect("the field shows");
    let ghost_x = |world: &World| {
        world
            .screen()
            .bounds(Target::key("new-session.ghost"))
            .expect("the ghost shows")[0]
            - field[0]
    };

    type_path(&mut world, "/srv/a");
    let after_six = ghost_x(&world);
    world.gesture(|app| app.type_text("l"));
    world.advance(Duration::from_millis(200));
    let after_seven = ghost_x(&world);

    assert!(
        after_six > 0.0 && after_six < field[2] / 4.0,
        "the ghost starts right after six typed characters, {after_six} points into a {} point field",
        field[2]
    );
    assert!(
        after_seven > after_six,
        "one more typed character moves the ghost on: {after_six} then {after_seven}"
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
    assert_eq!(said(&world), "Shell does not support yolo mode");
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

#[test]
fn tab_shows_every_control_whole_in_the_smallest_window() {
    const RECENTS: &[&str] = &[
        "/home/me/src/repo00",
        "/home/me/src/repo01",
        "/home/me/src/repo02",
        "/home/me/src/repo03",
        "/home/me/src/repo04",
        "/home/me/src/repo05",
        "/home/me/src/repo06",
        "/home/me/src/repo07",
        "/home/me/src/repo08",
        "/home/me/src/repo09",
        "/home/me/src/repo10",
        "/home/me/src/repo11",
    ];
    let mut world = busy_desktop(RECENTS);
    world.resize((533.0, 400.0));
    open_dialog(&mut world);
    super::reach::tab_round_shows_whole(&mut world, "").unwrap_or_else(|why| panic!("{why}"));
}
