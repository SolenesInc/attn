use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use attn_app::{Action, Binding, Keymap};
use attn_protocol::{
    AutomationProvenance, CommandUsage, Desktop, DesktopPane, GetCommandUsageResultMessage,
    InitialStateMessage, Profile, ProfileID, RecordCommandUsageResultMessage, Session,
    SessionUnregisteredMessage,
};
use attn_testkit::{Daemon, Request, Target, World, key_event, message};
use rune::{Key, KeyEvent, Mods};
use serde_json::{Value, json};

use super::queue::ago;

fn profile(id: &str, name: &str, current: &str) -> Profile {
    Profile {
        id: ProfileID::new(id),
        name: name.into(),
        current_desktop_id: current.into(),
        ..Profile::default()
    }
}

fn desktop(id: &str, profile: &str, slot: i64, panes: Vec<DesktopPane>) -> Desktop {
    Desktop {
        id: id.into(),
        name: String::new(),
        order_key: format!("k{slot}"),
        shortcut_slot: Some(slot),
        active_pane_id: panes.first().map(|p| p.pane_id.clone()).unwrap_or_default(),
        panes,
        profile_id: ProfileID::new(profile),
        ..Desktop::default()
    }
}

fn agent_pane(session: &str) -> DesktopPane {
    DesktopPane {
        desktop_id: "d1".into(),
        pane_id: format!("p-{session}"),
        session_id: attn_protocol::SessionID::new(session),
        runtime_id: attn_protocol::TerminalID::new(format!("rt-{session}")),
        kind: attn_protocol::LayoutPaneKind::Agent,
        title: session.into(),
    }
}

fn session(id: &str) -> Session {
    Session {
        id: attn_protocol::SessionID::new(id),
        label: id.into(),
        agent: "claude".into(),
        state: attn_protocol::SessionState::Idle,
        profile_id: ProfileID::new("work"),
        ..Session::default()
    }
}

fn initial(desktops: Vec<Desktop>, sessions: Vec<Session>) -> InitialStateMessage {
    InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![
            profile("work", "Work", "d1"),
            profile("side", "Side", "s1"),
        ]),
        desktops: Some(desktops),
        sessions: Some(sessions),
        settings: Some(BTreeMap::new()),
        ..InitialStateMessage::new()
    }
}

fn two_desktops() -> Vec<Desktop> {
    vec![
        desktop("d1", "work", 1, vec![]),
        desktop("d2", "work", 2, vec![]),
        desktop("s1", "side", 1, vec![]),
    ]
}

fn used(command: &str, score: f64, at: &str) -> CommandUsage {
    CommandUsage {
        command_id: command.into(),
        score,
        last_used_at: at.into(),
    }
}

pub(super) fn history(request: &Request, entries: Vec<CommandUsage>) -> Value {
    message(GetCommandUsageResultMessage {
        request_id: request["request_id"].as_str().unwrap().into(),
        profile_id: ProfileID::new(request["profile_id"].as_str().unwrap()),
        success: true,
        entries,
        ..GetCommandUsageResultMessage::new()
    })
}

/// A daemon that answers every history read with `entries`.
pub(super) fn daemon(state: InitialStateMessage, entries: Vec<CommandUsage>) -> Daemon {
    let daemon = Daemon::scripted().state(state);
    daemon
        .on("get_command_usage", move |r| history(r, entries.clone()))
        .on("record_command_usage", |r| {
            message(RecordCommandUsageResultMessage {
                request_id: r["request_id"].as_str().unwrap().into(),
                success: true,
                ..RecordCommandUsageResultMessage::new()
            })
        });
    daemon
}

fn hold(world: &World, cmd: &str) -> Arc<Mutex<Vec<Request>>> {
    let held: Arc<Mutex<Vec<Request>>> = Arc::default();
    let keep = held.clone();
    world
        .daemon
        .on(cmd, move |r| keep.lock().unwrap().push(r.clone()));
    held
}

pub(super) fn chord(action: Action) -> KeyEvent {
    match Keymap::from_setting(None, attn_testkit::platform()).binding(&action) {
        Some(Binding::Chord(chord)) => key_event(&chord),
        other => panic!("{} has no single chord: {other:?}", action.id()),
    }
}

fn press_action(world: &mut World, action: Action) {
    let ev = chord(action);
    world.gesture(|app| app.key(ev));
}

pub(super) fn press(world: &mut World, key: Key) {
    world.gesture(|app| {
        app.key(KeyEvent {
            key,
            mods: Mods::default(),
        })
    });
}

fn retype(world: &mut World, text: &str) {
    let field = world.screen().get(Target::key("palette.field"));
    for _ in 0..field.value.unwrap_or_default().chars().count() {
        press(world, Key::Backspace);
    }
    world.gesture(|app| app.type_text(text));
}

fn query(world: &World) -> String {
    world
        .screen()
        .get(Target::key("palette.field"))
        .value
        .unwrap_or_default()
}

pub(super) fn titles(world: &World) -> Vec<String> {
    world
        .screen()
        .all(Target::role("list-box-option"))
        .into_iter()
        .filter(|n| {
            n.key
                .as_deref()
                .is_some_and(|k| k.starts_with("palette.row."))
        })
        .filter_map(|n| n.name)
        .collect()
}

/// The highlighted row's title, as a screen reader hears it from the focused field.
fn highlighted(world: &World) -> Option<String> {
    let screen = world.screen();
    let shown = screen
        .all(Target::role("list-box-option"))
        .into_iter()
        .find(|n| n.is("selected"));
    let heard = screen.active_option();
    assert_eq!(heard, shown, "the field names the highlighted row");
    heard.and_then(|n| n.name)
}

fn palette_named(world: &World) -> Option<String> {
    world
        .screen()
        .find(Target::key("palette.dialog"))
        .and_then(|n| n.name)
}

fn text_of(world: &World, key: &str) -> Option<String> {
    world.screen().find(Target::key(key)).and_then(|n| n.name)
}

fn records(world: &World) -> Vec<(String, String)> {
    world
        .daemon
        .sent_of("record_command_usage")
        .iter()
        .map(|r| {
            (
                r["profile_id"].as_str().unwrap().to_owned(),
                r["command_id"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

fn shortcuts_used(world: &World) -> Vec<String> {
    world
        .daemon
        .sent_of("record_analytics")
        .iter()
        .filter(|r| r["name"] == "shortcut")
        .map(|r| r["props"]["id"].as_str().unwrap().to_owned())
        .collect()
}

fn notice(world: &World) -> Option<String> {
    text_of(world, "notice.text")
}

fn rest(world: &mut World) {
    world.advance(Duration::from_secs(6));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn the_palette_keeps_the_query_while_history_loads_and_offers_commands_once_it_arrives() {
    let mut world = World::start(daemon(initial(two_desktops(), vec![]), vec![]));
    let asked = hold(&world, "get_command_usage");
    press_action(&mut world, Action::UiCommandPalette);
    assert_eq!(
        text_of(&world, "palette.empty").as_deref(),
        Some("Loading command history…")
    );

    world.gesture(|app| app.type_text("keyboard"));
    press(&mut world, Key::Enter);
    assert!(records(&world).is_empty());

    let request = asked.lock().unwrap().remove(0);
    world.daemon.reply_to(&request, history(&request, vec![]));
    world.settle();

    assert_eq!(query(&world), ">keyboard");
    assert_eq!(
        titles(&world),
        [
            "Keyboard shortcuts",
            "Customize keyboard shortcuts",
            "Create diagnostic report"
        ]
    );
    assert!(text_of(&world, "palette.count").is_some_and(|c| c.starts_with("3 of ")));
    assert_eq!(world.daemon.sent_of("get_command_usage").len(), 1);
    assert!(records(&world).is_empty());
    rest(&mut world);
}

#[test]
fn a_command_picked_by_enter_or_by_pointer_counts_once_and_runs() {
    for by_pointer in [false, true] {
        let mut state = initial(two_desktops(), vec![]);
        state.settings = Some(BTreeMap::from([(
            "analytics.enabled".to_owned(),
            "true".to_owned(),
        )]));
        let mut world = World::start(daemon(state, vec![]));
        if by_pointer {
            press_action(&mut world, Action::UiActionMenu);
            world.gesture(|app| app.type_text(">keyboard"));
            world.gesture(|app| app.click(Target::key("palette.row.command:keyboard-shortcuts")));
        } else {
            press_action(&mut world, Action::UiCommandPalette);
            world.gesture(|app| app.type_text("keyboard"));
            press(&mut world, Key::Enter);
        }

        assert_eq!(
            records(&world),
            [("work".to_owned(), "keyboard-shortcuts".to_owned())]
        );
        assert!(world.screen().find(Target::key("palette")).is_none());
        assert!(
            world
                .screen()
                .find(Target::role("dialog").name("Keyboard Shortcuts"))
                .is_some()
        );
        assert_eq!(world.daemon.sent_of("get_command_usage").len(), 1);
        let opened_by = if by_pointer {
            Action::UiActionMenu
        } else {
            Action::UiCommandPalette
        };
        assert_eq!(shortcuts_used(&world), [opened_by.id()]);
        rest(&mut world);
    }
}

#[test]
fn an_agent_picked_in_a_palette_opened_from_a_focused_button_takes_the_keys() {
    let mut work = super::sidebar::desktop(
        "d1",
        "a",
        "Work",
        vec![super::sidebar::pane("d1", "p0", "api")],
    );
    work.profile_id = ProfileID::new("work");
    work.panes[0].runtime_id = attn_protocol::TerminalID::new("rt-api");
    work.active_pane_id = "p0".into();
    let state = initial(vec![work.clone()], vec![session("api"), session("web")]);
    let scripted = daemon(super::queue::from_home(state), vec![]);
    super::queue::answer_shows(
        &scripted,
        profile("work", "Work", "d1"),
        vec![super::queue::home_desktop(), work],
    );
    let mut world = World::start(scripted);
    world.gesture(|app| app.runtime.set_full_keyboard_access(true));
    for _ in 0..20 {
        if world.screen().focused().and_then(|n| n.key).as_deref() == Some("titlebar.commands") {
            break;
        }
        press(&mut world, Key::Tab);
    }
    open_agents(&mut world);
    world.gesture(|app| app.type_text("api"));
    press(&mut world, Key::Enter);
    assert!(world.screen().find(Target::key("palette")).is_none());

    world.gesture(|app| app.type_text("x"));
    let typed: Vec<Value> = world
        .daemon
        .sent_of("pty_input")
        .iter()
        .map(|m| m["id"].clone())
        .collect();
    assert_eq!(typed, ["rt-api"]);
}

type OpenDialog = fn(&mut World);

#[test]
fn a_dialog_opened_from_the_palette_or_its_keys_returns_focus_to_the_control_focused_before() {
    let routes: [(&str, OpenDialog); 4] = [
        ("the palette's Settings", |world| {
            run_command(world, "Settings")
        }),
        ("the palette's New agent", |world| {
            run_command(world, "New agent")
        }),
        ("the palette's sessions list", |world| {
            run_command(world, "Open the sessions list")
        }),
        ("the Settings keys", |world| {
            press_action(world, Action::UiOpenSettings)
        }),
    ];
    for (route, open) in routes {
        let mut world = World::start(daemon(initial(vec![], vec![]), vec![]));
        world.gesture(|app| app.runtime.set_full_keyboard_access(true));
        let focused = |world: &World| world.screen().focused().and_then(|n| n.key);
        for _ in 0..30 {
            if focused(&world).as_deref() == Some("titlebar.commands") {
                break;
            }
            press(&mut world, Key::Tab);
        }
        assert_eq!(focused(&world).as_deref(), Some("titlebar.commands"));
        press(&mut world, Key::Tab);
        let after_it = focused(&world);
        world.gesture(|app| {
            app.key(KeyEvent {
                key: Key::Tab,
                mods: Mods {
                    shift: true,
                    ..Mods::default()
                },
            })
        });
        assert_eq!(focused(&world).as_deref(), Some("titlebar.commands"));

        open(&mut world);
        assert!(
            world.screen().find(Target::key("palette")).is_none(),
            "{route}"
        );
        let inside = focused(&world);
        assert!(
            inside
                .as_deref()
                .is_some_and(|k| !k.starts_with("titlebar.")),
            "{route} focuses its dialog, not {inside:?}"
        );
        press(&mut world, Key::Escape);
        assert_eq!(
            focused(&world).as_deref(),
            Some("titlebar.commands"),
            "{route}"
        );
        press(&mut world, Key::Tab);
        assert_eq!(
            focused(&world),
            after_it,
            "Tab continues from the control after {route}"
        );
    }
}

#[test]
fn a_stronger_match_beats_pins_and_use_and_the_agent_on_screen_pins_its_commands() {
    let mut world = World::start(daemon(
        initial(
            vec![desktop("d1", "work", 1, vec![agent_pane("s1")])],
            vec![session("s1")],
        ),
        vec![
            used("home", 100.0, "2026-10-04T12:00:00Z"),
            used("new-agent", 20.0, "2026-10-04T12:00:00Z"),
        ],
    ));
    world.open_desktop();
    press_action(&mut world, Action::UiCommandPalette);

    let all = titles(&world);
    let at = |title: &str| all.iter().position(|t| t == title).unwrap();
    assert!(at("Mark as priority") < at("Home"), "{all:?}");
    assert!(at("Home") < at("New agent"), "{all:?}");

    world.gesture(|app| app.type_text("agent"));
    let matched = titles(&world);
    let at = |title: &str| matched.iter().position(|t| t == title).unwrap();
    assert!(at("New agent") < at("Mark as priority"), "{matched:?}");
    assert_eq!(world.daemon.sent_of("get_command_usage").len(), 1);
    rest(&mut world);
}

#[test]
fn a_late_answer_is_dropped_and_failed_reads_and_writes_say_so_without_blocking_commands() {
    let mut world = World::start(daemon(initial(two_desktops(), vec![]), vec![]));
    let asked = hold(&world, "get_command_usage");
    press_action(&mut world, Action::UiCommandPalette);
    press(&mut world, Key::Escape);
    press_action(&mut world, Action::UiCommandPalette);
    let stale = asked.lock().unwrap().remove(0);
    world.daemon.reply_to(&stale, history(&stale, vec![]));
    world.settle();
    assert!(titles(&world).is_empty());

    let current = asked.lock().unwrap().remove(0);
    world.daemon.reply_to(
        &current,
        message(GetCommandUsageResultMessage {
            request_id: current["request_id"].as_str().unwrap().into(),
            profile_id: ProfileID::new("work"),
            success: false,
            error: Some("History unavailable".into()),
            ..GetCommandUsageResultMessage::new()
        }),
    );
    world.settle();
    assert_eq!(titles(&world)[0], "New agent");
    assert_eq!(
        notice(&world).as_deref(),
        Some("Command history: History unavailable")
    );

    world.daemon.on("record_command_usage", |r| {
        message(RecordCommandUsageResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: false,
            error: Some("History write refused".into()),
            ..RecordCommandUsageResultMessage::new()
        })
    });
    world.gesture(|app| app.type_text("keyboard"));
    press(&mut world, Key::Enter);

    assert!(
        world
            .screen()
            .find(Target::role("dialog").name("Keyboard Shortcuts"))
            .is_some()
    );
    assert_eq!(
        notice(&world).as_deref(),
        Some("Command history: History write refused")
    );
    assert_eq!(records(&world).len(), 1);
    assert_eq!(world.daemon.sent_of("get_command_usage").len(), 2);
    rest(&mut world);
}

#[test]
fn the_palette_turns_to_commands_on_a_leading_angle_and_its_keys_turn_or_close_it() {
    let mut world = World::start(daemon(initial(two_desktops(), vec![]), vec![]));
    press_action(&mut world, Action::UiActionMenu);
    assert_eq!(palette_named(&world).as_deref(), Some("Agents"));
    assert_eq!(
        text_of(&world, "palette.empty").as_deref(),
        Some("No match")
    );

    world.gesture(|app| app.type_text(">home"));
    assert_eq!(palette_named(&world).as_deref(), Some("Commands"));
    assert_eq!(titles(&world), ["Home", "Tile look: islands"]);
    assert!(text_of(&world, "palette.count").is_some_and(|c| c.starts_with("2 of ")));

    press_action(&mut world, Action::UiActionMenu);
    assert_eq!(query(&world), "home");
    assert_eq!(palette_named(&world).as_deref(), Some("Agents"));
    press_action(&mut world, Action::UiCommandPalette);
    assert_eq!(query(&world), ">home");
    press_action(&mut world, Action::UiCommandPalette);
    assert!(world.screen().find(Target::key("palette")).is_none());

    press_action(&mut world, Action::UiCommandPalette);
    assert_eq!(query(&world), ">");
    press(&mut world, Key::Backspace);
    assert_eq!(palette_named(&world).as_deref(), Some("Agents"));
    assert_eq!(world.daemon.sent_of("get_command_usage").len(), 2);
    rest(&mut world);
}

#[test]
fn arrows_move_the_highlight_without_wrapping_and_an_edit_puts_it_back_on_top() {
    let mut world = World::start(daemon(initial(two_desktops(), vec![]), vec![]));
    press_action(&mut world, Action::UiCommandPalette);
    world.gesture(|app| app.type_text("go to desk"));
    assert_eq!(titles(&world), ["Go to Desktop 1", "Go to Desktop 2"]);
    assert_eq!(highlighted(&world).as_deref(), Some("Go to Desktop 1"));

    press(&mut world, Key::Up);
    assert_eq!(highlighted(&world).as_deref(), Some("Go to Desktop 1"));
    press(&mut world, Key::Down);
    press(&mut world, Key::Down);
    assert_eq!(highlighted(&world).as_deref(), Some("Go to Desktop 2"));

    world.gesture(|app| app.type_text(" "));
    assert_eq!(highlighted(&world).as_deref(), Some("Go to Desktop 1"));
    press(&mut world, Key::Down);
    press(&mut world, Key::Enter);

    let current: Vec<String> = world
        .daemon
        .sent_of("desktop_set_current")
        .iter()
        .map(|r| r["desktop_id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(current, ["d2"]);
    rest(&mut world);
}

fn crew_and_queue() -> InitialStateMessage {
    let member = |id: &str, chief: bool| Session {
        crew_member: Some(if chief { "chief" } else { id }.into()),
        chief_of_staff: chief.then_some(true),
        ..session(id)
    };
    let turn = |id: &str, minutes: i64| Session {
        turn_owed: Some(true),
        turn_opened_at: Some(ago(minutes)),
        state: attn_protocol::SessionState::WaitingInput,
        ..session(id)
    };
    let run = Session {
        automation: Some(AutomationProvenance {
            definition_name: "nightly".into(),
            run_id: "r1".into(),
            trigger_type: "schedule".into(),
            ..AutomationProvenance::default()
        }),
        ..session("run-1")
    };
    let snoozed = Session {
        turn_owed: Some(true),
        turn_snoozed_until: Some("2099-01-01T00:00:00Z".into()),
        ..session("snoozed-agent")
    };
    let sessions = vec![
        member("chief-1", true),
        member("gardener", false),
        turn("newer-turn", 10),
        settled_working("settled-agent"),
        run,
        turn("older-turn", 120),
        snoozed,
    ];
    let on = |desktop: &str, ids: &[&str]| -> Vec<DesktopPane> {
        ids.iter()
            .map(|id| DesktopPane {
                desktop_id: desktop.into(),
                ..agent_pane(id)
            })
            .collect()
    };
    let mut d1 = desktop(
        "d1",
        "work",
        1,
        on(
            "d1",
            &[
                "chief-1",
                "gardener",
                "older-turn",
                "settled-agent",
                "run-1",
            ],
        ),
    );
    d1.tree_json = r#"{"type":"tile","tile_id":"tile-docs","tile_kind":"browser","tile_params":"https://docs.test"}"#.into();
    let mut d2 = desktop("d2", "work", 0, on("d2", &["newer-turn", "snoozed-agent"]));
    d2.shortcut_slot = None;
    let mut state = initial(vec![d1, d2], sessions);
    state.settings = Some(BTreeMap::from([(
        "queue_mode_enabled".to_owned(),
        "true".to_owned(),
    )]));
    state
}

fn settled_working(id: &str) -> Session {
    Session {
        state: attn_protocol::SessionState::Working,
        ..session(id)
    }
}

/// At rest but for the next minute a turn's age reads differently, as the queue sidebar
/// beside the palette wakes for it.
fn rest_but_for_ages(world: &mut World) {
    world.advance(Duration::from_secs(6));
    let now = world.now().as_secs_f64();
    let wake = world.runtime().wake_deadline();
    assert!(wake.is_some_and(|at| at - now >= 20.0), "{wake:?} at {now}");
}

fn open_agents(world: &mut World) {
    press_action(world, Action::UiActionMenu);
}

fn row_text(world: &World, row: &str, part: &str) -> Option<String> {
    text_of(world, &format!("palette.row.{row}.{part}"))
}

fn hints(world: &World) -> Vec<String> {
    (0..)
        .map_while(|i| text_of(world, &format!("palette.hint.{i}")))
        .collect()
}

#[test]
fn the_agents_face_lists_the_crew_then_turns_agents_runs_snoozed_agents_and_tiles() {
    let mut world = World::start(daemon(crew_and_queue(), vec![]));
    open_agents(&mut world);

    assert_eq!(
        titles(&world),
        [
            "chief-1",
            "gardener",
            "older-turn",
            "newer-turn",
            "settled-agent",
            "run-1",
            "snoozed-agent",
            "docs.test"
        ]
    );
    assert_eq!(text_of(&world, "palette.count").as_deref(), Some("8 of 8"));
    assert_eq!(highlighted(&world).as_deref(), Some("chief-1"));

    let keymap = Keymap::from_setting(None, attn_testkit::platform());
    let label = |action: Action| keymap.binding(&action).map(|b| keymap.label(b));
    assert_eq!(
        row_text(&world, "agent:older-turn", "tag"),
        label(Action::SessionJumpToWaiting)
    );
    assert_eq!(row_text(&world, "agent:newer-turn", "tag"), None);
    assert_eq!(
        row_text(&world, "agent:older-turn", "age").as_deref(),
        Some("2h")
    );
    assert_eq!(
        row_text(&world, "agent:older-turn", "slot"),
        label(Action::DesktopSelect1)
    );
    assert_eq!(
        row_text(&world, "agent:newer-turn", "slot").as_deref(),
        Some("·")
    );
    let statuses: Vec<_> = [
        "chief-1",
        "older-turn",
        "settled-agent",
        "run-1",
        "snoozed-agent",
    ]
    .iter()
    .map(|id| row_text(&world, &format!("agent:{id}"), "status").unwrap())
    .collect();
    assert_eq!(statuses, ["chief", "waiting", "working", "idle", "snoozed"]);
    assert_eq!(
        row_text(&world, "agent:gardener", "crew").as_deref(),
        Some("· crew")
    );
    assert_eq!(row_text(&world, "agent:chief-1", "crew"), None);
    assert_eq!(
        row_text(&world, "tile:d1:tile-docs", "kind").as_deref(),
        Some("WEB")
    );
    rest_but_for_ages(&mut world);
}

#[test]
fn a_query_filters_every_kind_of_row_and_drops_the_queue_tag() {
    let mut world = World::start(daemon(crew_and_queue(), vec![]));
    open_agents(&mut world);

    world.gesture(|app| app.type_text("nightly"));
    assert_eq!(titles(&world), ["run-1"]);
    assert_eq!(text_of(&world, "palette.count").as_deref(), Some("1 of 8"));

    retype(&mut world, "web");
    assert_eq!(titles(&world), ["docs.test"]);

    retype(&mut world, "gardener");
    assert_eq!(titles(&world), ["gardener"]);

    retype(&mut world, "turn");
    assert_eq!(titles(&world), ["older-turn", "newer-turn"]);
    assert_eq!(row_text(&world, "agent:older-turn", "tag"), None);

    retype(&mut world, "nobody");
    assert_eq!(
        text_of(&world, "palette.empty").as_deref(),
        Some("No match")
    );
    rest_but_for_ages(&mut world);
}

fn on_one_desktop(sessions: Vec<Session>) -> World {
    let panes = sessions.iter().map(|s| agent_pane(s.id.as_str())).collect();
    World::start(daemon(
        initial(vec![desktop("d1", "work", 1, panes)], sessions),
        vec![],
    ))
}

fn fixing_the_uploader() -> Session {
    Session {
        label: "Fix the retry uploader".into(),
        ..session("3f9a2c4e-8b1d-4c6e-9a7f-2d5e8c1b4a6f")
    }
}

#[test]
fn an_id_finds_its_agent_from_its_start_not_its_inside_or_three_characters_and_a_pick_shows_it() {
    let neighbour = Session {
        label: "Review the upload fix".into(),
        ..session("3f9a2c50-8b1d-4c6e-9a7f-2d5e8c1b4a6f")
    };
    let deface = Session {
        label: "Deface the wall".into(),
        ..session("01234567-89ab-7cde-8f01-23456789abcd")
    };
    let face_inside = Session {
        label: "Rework the ledger".into(),
        ..session("e78dface-f4c4-4eb6-8c45-b4bd58ddface")
    };
    let mut world = on_one_desktop(vec![neighbour, deface, face_inside, fixing_the_uploader()]);
    open_agents(&mut world);

    for id in [
        "ag-7yd2rk",
        "7yd2rk",
        "AG-7YD2RK",
        "3f9a2c4e",
        "3f9a2c4e-8b1d-4c6e-9a7f-2d5e8c1b4a6f",
    ] {
        retype(&mut world, id);
        assert_eq!(titles(&world), ["Fix the retry uploader"], "{id}");
    }
    retype(&mut world, "ag-7yd2");
    assert_eq!(titles(&world).len(), 2, "both ids start with it");

    retype(&mut world, "face");
    assert_eq!(titles(&world), ["Deface the wall"]);
    for unfound in ["2c4e", "3f9", "ag-", "7yd", "3f9a2c4e 8b1d"] {
        retype(&mut world, unfound);
        assert_eq!(titles(&world), [""; 0], "{unfound}");
    }

    retype(&mut world, "ag-7yd2rk");
    press(&mut world, Key::Enter);
    let shown = world.daemon.sent_of("desktop_show_session");
    assert_eq!(shown.len(), 1);
    assert_eq!(
        shown[0]["session_id"],
        "3f9a2c4e-8b1d-4c6e-9a7f-2d5e8c1b4a6f"
    );
    rest(&mut world);
}

#[test]
fn the_queue_keys_act_on_the_highlighted_agent_and_leave_the_palette_open() {
    let mut world = World::start(daemon(crew_and_queue(), vec![]));
    open_agents(&mut world);
    world.gesture(|app| app.type_text("older"));

    let footer = hints(&world);
    assert!(footer.iter().any(|h| h.ends_with(" settle")), "{footer:?}");
    assert!(footer.iter().any(|h| h.ends_with(" snooze")), "{footer:?}");

    press_action(&mut world, Action::SessionSettle);
    press_action(&mut world, Action::SessionPriority);

    let settled = world.daemon.sent_of("settle_turn");
    assert_eq!(settled.len(), 1);
    assert_eq!(settled[0]["session_id"], "older-turn");
    let priority = world.daemon.sent_of("set_session_priority");
    assert_eq!(priority.len(), 1);
    assert_eq!(priority[0]["session_id"], "older-turn");
    assert_eq!(priority[0]["priority"], true);
    assert_eq!(palette_named(&world).as_deref(), Some("Agents"));

    retype(&mut world, "run");
    let footer = hints(&world);
    assert!(!footer.iter().any(|h| h.contains("settle")), "{footer:?}");
    press_action(&mut world, Action::SessionSettle);
    assert_eq!(world.daemon.sent_of("settle_turn").len(), 1);
    rest_but_for_ages(&mut world);
}

#[test]
fn snoozing_from_the_palette_offers_the_choices_and_comes_back_to_the_agent() {
    let mut world = World::start(daemon(crew_and_queue(), vec![]));
    open_agents(&mut world);
    world.gesture(|app| app.type_text("older"));

    press_action(&mut world, Action::SessionSnooze);
    assert_eq!(palette_named(&world).as_deref(), Some("Snooze older-turn"));
    assert_eq!(query(&world), "");
    assert_eq!(
        titles(&world),
        [
            "For 30 minutes",
            "For an hour",
            "For 2 hours",
            "For 4 hours",
            "For 8 hours",
            "Until tomorrow",
            "Until Saturday",
            "Until Monday"
        ]
    );
    press(&mut world, Key::Down);
    press(&mut world, Key::Enter);

    let snoozed = world.daemon.sent_of("snooze_turn");
    assert_eq!(snoozed.len(), 1);
    assert_eq!(snoozed[0]["session_id"], "older-turn");
    assert_eq!(palette_named(&world).as_deref(), Some("Agents"));
    assert_eq!(query(&world), "older");
    assert_eq!(highlighted(&world).as_deref(), Some("older-turn"));

    press_action(&mut world, Action::SessionSnooze);
    press(&mut world, Key::Escape);
    assert_eq!(palette_named(&world).as_deref(), Some("Agents"));
    assert_eq!(query(&world), "older");

    press_action(&mut world, Action::SessionSnooze);
    world.daemon.emit(SessionUnregisteredMessage {
        session: session("older-turn"),
        ..SessionUnregisteredMessage::new()
    });
    world.settle();
    assert_eq!(palette_named(&world).as_deref(), Some("Agents"));
    assert_eq!(query(&world), "older");
    assert_eq!(world.daemon.sent_of("snooze_turn").len(), 1);
    rest_but_for_ages(&mut world);
}

#[test]
fn move_to_desktop_command_picks_a_desktop_and_returns_to_commands_on_escape() {
    let mut d1 = desktop("d1", "work", 1, vec![agent_pane("s1")]);
    d1.active_pane_id = "md-1".into();
    d1.tree_json = r#"{"type":"split","split_id":"s-1","direction":"vertical","children":[{"type":"pane","pane_id":"pane-s1"},{"type":"tile","tile_id":"md-1","tile_kind":"markdown","tile_params":"/tmp/plan.md"}]}"#.into();
    let mut d2 = desktop("d2", "work", 2, vec![agent_pane("s2")]);
    d2.name = "Review".into();
    let d = daemon(
        initial(vec![d1, d2], vec![session("s1"), session("s2")]),
        vec![],
    );
    d.on("desktop_move_leaf", |r: &Request| {
        serde_json::json!({
            "event": "profile_action_result",
            "request_id": r["request_id"],
            "action": "desktop_move_leaf",
            "success": true,
        })
    });
    let mut world = World::start(d);
    world.open_desktop();

    press_action(&mut world, Action::UiCommandPalette);
    world.gesture(|app| app.type_text("move to desktop"));
    assert_eq!(highlighted(&world).as_deref(), Some("Move to desktop…"));
    press(&mut world, Key::Enter);

    assert_eq!(
        palette_named(&world).as_deref(),
        Some("Move plan.md to desktop")
    );
    assert_eq!(query(&world), "");
    assert_eq!(titles(&world), ["Review", "+ New desktop"]);

    press(&mut world, Key::Escape);
    assert_eq!(palette_named(&world).as_deref(), Some("Commands"));
    assert_eq!(query(&world), ">move to desktop");
    assert_eq!(highlighted(&world).as_deref(), Some("Move to desktop…"));

    press(&mut world, Key::Enter);
    world.gesture(|app| app.type_text("2"));
    assert_eq!(titles(&world), ["Review"]);
    press(&mut world, Key::Enter);

    assert_eq!(palette_named(&world), None);
    let moved = world.daemon.sent_of("desktop_move_leaf");
    assert_eq!(moved.len(), 1, "{moved:?}");
    assert_eq!(moved[0]["source_desktop_id"], "d1");
    assert_eq!(moved[0]["leaf_id"], "md-1");
    assert_eq!(moved[0]["target_desktop_id"], "d2");
    let switched = world.daemon.sent_of("desktop_set_current");
    assert_eq!(switched.len(), 2, "{switched:?}");
    assert_eq!(switched[1]["desktop_id"], "d2");
    assert_eq!(
        records(&world),
        vec![
            ("work".into(), "move-to-desktop".into()),
            ("work".into(), "move-to-desktop".into()),
        ]
    );
    rest(&mut world);
}

fn one_agent(settings: &[(&str, &str)]) -> InitialStateMessage {
    let mut state = initial(
        vec![desktop("d1", "work", 1, vec![agent_pane("s1")])],
        vec![session("s1")],
    );
    state.settings = Some(
        settings
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
    );
    state
}

pub(super) fn run_command(world: &mut World, query: &str) {
    press_action(world, Action::UiCommandPalette);
    world.gesture(|app| app.type_text(query));
    press(world, Key::Enter);
}

fn retype_field(world: &mut World, field: Target, text: &str) {
    let field = world.screen().get(field);
    for _ in 0..field.value.unwrap_or_default().chars().count() {
        press(world, Key::Backspace);
    }
    world.gesture(|app| app.type_text(text));
}

fn capping(settings: &[(&str, &str)]) -> attn_testkit::Daemon {
    let world_daemon = daemon(one_agent(settings), vec![]);
    world_daemon.on("set_session_context_window_cap", |r| {
        let cap = r["cap"].as_i64().unwrap();
        let fits = cap == 0 || cap >= 10_000;
        message(attn_protocol::SessionContextWindowCapResultMessage {
            session_id: attn_protocol::SessionID::new(r["session_id"].as_str().unwrap()),
            cap,
            success: fits,
            error: (!fits)
                .then(|| format!("context window cap must be 0 or at least 10000; got {cap}")),
            ..attn_protocol::SessionContextWindowCapResultMessage::new()
        })
    });
    world_daemon
}

#[test]
fn the_palette_caps_the_context_window_of_a_claude_agent_and_shows_the_daemons_refusal() {
    let mut world = World::start(capping(&[]));
    world.open_desktop();

    run_command(&mut world, "cap s1");
    let field = world
        .screen()
        .get(Target::role("text-input").name("Cap in tokens"));
    assert_eq!(field.value.as_deref(), Some(""));

    world.gesture(|app| app.type_text("lots"));
    press(&mut world, Key::Enter);
    assert_eq!(
        text_of(&world, "dialog/dialog.body/value.error").as_deref(),
        Some("Enter a whole number")
    );
    assert!(
        world
            .daemon
            .sent_of("set_session_context_window_cap")
            .is_empty()
    );

    retype_field(
        &mut world,
        Target::role("text-input").name("Cap in tokens"),
        "500",
    );
    press(&mut world, Key::Enter);
    assert_eq!(
        text_of(&world, "dialog/dialog.body/value.error").as_deref(),
        Some("context window cap must be 0 or at least 10000; got 500")
    );

    retype_field(
        &mut world,
        Target::role("text-input").name("Cap in tokens"),
        "800000",
    );
    press(&mut world, Key::Enter);
    let caps: Vec<_> = world
        .daemon
        .sent_of("set_session_context_window_cap")
        .iter()
        .map(|r| (r["session_id"].clone(), r["cap"].clone()))
        .collect();
    assert_eq!(
        caps,
        [(json!("s1"), json!(500)), (json!("s1"), json!(800000))]
    );
    assert!(world.screen().find(Target::role("dialog")).is_none());
    rest(&mut world);
}

#[test]
fn rename_from_the_palette_prefills_the_name_and_shows_the_daemons_refusal_until_a_name_is_taken() {
    let at_home = super::queue::from_home(one_agent(&[]));
    let desktops = at_home.desktops.clone().unwrap();
    let world_daemon = daemon(at_home, vec![]);
    super::queue::answer_desktop_switches(&world_daemon, profile("work", "Work", "d1"), desktops);
    let refusal = "name is 49 characters, over the 48-character limit";
    world_daemon.on("rename_session", move |r| {
        let label = r["label"].as_str().unwrap();
        message(attn_protocol::RenameResultMessage {
            cmd: "rename_session".into(),
            id: attn_protocol::SessionID::new(r["session_id"].as_str().unwrap()),
            success: label.chars().count() <= 48,
            error: (label.chars().count() > 48).then(|| refusal.to_owned()),
            ..attn_protocol::RenameResultMessage::new()
        })
    });
    let mut world = World::start(world_daemon);
    press_action(&mut world, Action::UiCommandPalette);
    world.gesture(|app| app.type_text("rename"));
    assert!(titles(&world).is_empty());
    press(&mut world, Key::Escape);

    world.gesture(|app| app.click(Target::key("sidebar.desktop.d1")));
    run_command(&mut world, "rename");
    press(&mut world, Key::Escape);
    assert!(world.screen().find(Target::key("session.rename")).is_none());
    run_command(&mut world, "rename");
    let field = world.screen().get(Target::key("session.rename.field"));
    assert_eq!(field.value.as_deref(), Some("s1"));

    world.gesture(|app| app.type_text(&"x".repeat(49)));
    press(&mut world, Key::Enter);
    assert_eq!(
        text_of(&world, "session.rename.refused").as_deref(),
        Some(refusal)
    );
    assert!(world.screen().find(Target::key("session.rename")).is_some());

    retype_field(
        &mut world,
        Target::key("session.rename.field"),
        &"🙂".repeat(48),
    );
    press(&mut world, Key::Enter);
    let labels: Vec<_> = world
        .daemon
        .sent_of("rename_session")
        .iter()
        .map(|r| r["label"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(labels, ["x".repeat(49), "🙂".repeat(48)]);
    assert!(world.screen().find(Target::key("session.rename")).is_none());
    rest(&mut world);
}
