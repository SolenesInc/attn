//! The commands an ask offers open in terminals the ask holds, drawn in its panel.

use attn_app::Action;
use std::collections::BTreeMap;

use attn_protocol::{
    Ask, AskCommand, AskCommandRun, AskReference, AttachBlock, AttachResultMessage, AttachSnapshot,
    InitialStateMessage, ModuleScreen, ModuleSourceEvent, OutpostInfo,
    ProfileArrangementChangedMessage, ProfileID, Session, SessionRegisteredMessage,
    TerminalBinding, TerminalBindingsUpdatedMessage,
};
use attn_term::{FONT_SIZE, Metrics, SNAPSHOT_FORMAT, Vt};
use attn_testkit::tree::{pane, row, tile};
use attn_testkit::{Answer, Target, World, message};
use base64::Engine;
use rune::Ime;
use serde_json::json;

use super::asks::{
    api_working, ask, click, has, letter, name, open_sheet, prose, question, start_on,
};
use super::queue::one_desktop;
use super::sidebar::chord;
use super::terminal::output_frame_to;
use super::terminal_view::paste_key;

pub(super) const ASK: &str = "a-far";

/// An ask from an agent on outpost far: one command addressed to a folder there, one at the
/// ask's own place.
fn asked() -> Ask {
    let mut asked = ask(
        ASK,
        "api",
        "Check the shop",
        5,
        vec![
            question("q1", "single", "Ship it?", &["Yes", "No"]),
            prose(
                "Run the checks:\n\n```sh far:/srv/shop\nmake check\n```\n\nThen list it:\n\n```bash\nls -la\n```\n",
            ),
        ],
    );
    asked.base_dir = "/far/agent".into();
    asked.host = Some("host-1".into());
    asked.cwd = Some("/far/agent".into());
    asked.references = Some(vec![AskReference {
        kind: attn_protocol::AskReferenceKind::Command,
        text: "far:/srv/shop".into(),
        host: Some("host-1".into()),
        path: "/srv/shop".into(),
        line: 3,
    }]);
    asked.commands = Some(vec![
        AskCommand {
            index: 1,
            shell: Some("bash".into()),
            tail: Some(true),
            file: None,
            runs: Some(vec![AskCommandRun {
                run: 1,
                machine: "far".into(),
                state: attn_protocol::AskCommandRunState::Ended,
                exit_code: Some(2),
                duration_ms: Some(1500),
                why: None,
            }]),
        },
        AskCommand {
            index: 2,
            file: Some("~/out/report.txt".into()),
            ..AskCommand::default()
        },
    ]);
    asked
}

fn far_state() -> InitialStateMessage {
    let mut state = one_desktop(vec![Session {
        host: Some("host-1".into()),
        ..api_working()
    }]);
    state.outposts = Some(vec![OutpostInfo {
        id: "host-1".into(),
        name: "far".into(),
        destination: "far".into(),
        state: attn_protocol::OutpostState::Connected,
        reach: attn_protocol::OutpostReach::Reachable,
        ..OutpostInfo::default()
    }]);
    state
}

fn start(state: InitialStateMessage) -> World {
    start_with(state, vec![asked()])
}

fn start_with(state: InitialStateMessage, asks: Vec<Ask>) -> World {
    attaching(start_on(state, asks, &[]))
}

pub(super) fn attaching(world: World) -> World {
    world.daemon.on("attach_session", |r| {
        message(AttachResultMessage {
            id: attn_protocol::TerminalID::new(r["id"].as_str().unwrap()),
            success: true,
            running: Some(true),
            ..AttachResultMessage::new()
        })
    });
    world
}

fn shell(id: &str, directory: &str) -> Session {
    Session {
        id: attn_protocol::SessionID::new(id),
        label: id.into(),
        agent: "shell".into(),
        state: attn_protocol::SessionState::Idle,
        directory: directory.into(),
        host: Some("host-1".into()),
        profile_id: ProfileID::new("work"),
        ..Session::default()
    }
}

fn held(session: &str, terminal: &str) -> TerminalBinding {
    held_by(ASK, session, terminal)
}

fn held_by(ask: &str, session: &str, terminal: &str) -> TerminalBinding {
    TerminalBinding {
        ask_id: Some(ask.into()),
        move_check: None,
        chat_sign_in: None,
        session_id: attn_protocol::SessionID::new(session),
        terminal_id: attn_protocol::TerminalID::new(terminal),
    }
}

/// The home answers a spawn into the ask: the shell's session, then the ask's binding to it.
fn bound(world: &mut World, session: &str, directory: &str, terminal: &str) {
    bound_to(world, ASK, shell(session, directory), terminal);
}

pub(super) fn bound_to(world: &mut World, ask: &str, shell: Session, terminal: &str) {
    let held = held_by(ask, shell.id.as_str(), terminal);
    world.daemon.emit(SessionRegisteredMessage {
        session: shell,
        ..SessionRegisteredMessage::new()
    });
    world.daemon.emit(TerminalBindingsUpdatedMessage {
        terminal_bindings: vec![held],
        ..TerminalBindingsUpdatedMessage::new()
    });
    world.settle();
}

pub(super) fn spawns(world: &World) -> Vec<serde_json::Value> {
    world.daemon.sent_of("spawn_session")
}

fn slots(world: &World, terminal: &str) -> usize {
    world
        .screen()
        .all(Target::key(format!("terminal.{terminal}")))
        .len()
}

pub(super) fn typed(world: &World, terminal: &str) -> String {
    (world.daemon.sent_of("pty_input").iter())
        .filter(|r| r["id"] == terminal)
        .map(|r| r["data"].as_str().unwrap_or_default().to_owned())
        .collect()
}

#[test]
fn a_command_runs_in_a_terminal_the_ask_holds_where_its_block_names_and_holding_the_keys() {
    let mut world = start(far_state());
    open_sheet(&mut world);
    assert_eq!(name(&world, "asks.command.0.place"), "far · /srv/shop");
    assert_eq!(
        name(&world, "asks.command.1.place"),
        "far · /far/agent",
        "a block with no address runs at the ask's place"
    );
    assert_eq!(
        name(&world, "asks.command.0.terms"),
        "Runs at once in bash. The agent gets its exit status and duration, and its last lines."
    );
    assert_eq!(
        name(&world, "asks.command.1.terms"),
        "Runs at once. The agent gets its exit status and duration, and the file ~/out/report.txt."
    );
    assert_eq!(
        name(&world, "asks.command.0.run.0"),
        "Run 1 on far: exit 2 after 1.5 s"
    );
    assert!(!has(&world, "asks.command.1.run.0"));

    letter(&mut world, "t");
    let sent = spawns(&world);
    assert_eq!(sent.len(), 1, "t opens the first command");
    let spawn = &sent[0];
    assert_eq!(spawn["agent"], "shell");
    assert_eq!(spawn["placement"]["ask_id"], ASK);
    assert_eq!(spawn["placement"]["ask_command"], 1);
    assert_eq!(spawn["typed"], "make check", "the block as the app read it");
    assert!(
        spawn["host"].is_null() && spawn["cwd"] == "",
        "the home places the block it names: {spawn}"
    );
    assert!(spawn["placement"]["desktop_id"].is_null(), "{spawn}");
    assert!(has(&world, "asks.panel.tab.0"));
    assert_eq!(name(&world, "asks.panel.note"), "Starting a shell…");

    let session = spawn["id"].as_str().unwrap().to_owned();
    bound(&mut world, &session, "/srv/shop", "rt-1");
    assert_eq!(
        slots(&world, "rt-1"),
        1,
        "one slot, in the panel\n{}",
        world.screen()
    );
    assert_eq!(name(&world, "asks.panel.tab.0"), "shop · far");
    let shown = world.daemon.sent_of("pty_resize");
    let shown = shown.iter().rfind(|r| r["id"] == "rt-1");
    assert_eq!(
        shown.map(|r| (&r["cols"], &r["rows"])),
        Some((&spawn["cols"], &spawn["rows"])),
        "the shell starts at the size the panel shows it at, so the home types the command at that width"
    );
    assert!(has(&world, "asks.sheet"), "Asks stays open");
    assert!(
        world
            .daemon
            .sent_of("attach_session")
            .iter()
            .any(|r| r["id"] == "rt-1"),
        "the panel's terminal attaches"
    );

    world.gesture(|app| app.type_text("x"));
    world.clipboard.set_text("p");
    world.gesture(|app| app.press(paste_key()));
    world.gesture(|app| app.runtime.ime(Ime::Commit("é".into())));
    world.gesture(|app| app.press("Tab"));
    world.gesture(|app| app.press("Escape"));
    world.settle();
    assert_eq!(
        typed(&world, "rt-1"),
        "xpé\t\u{1b}",
        "keys, a paste, composed text, Tab and Escape are the shell's"
    );
    assert!(has(&world, "asks.sheet"), "Escape stays in the shell");

    world.gesture(|app| app.key(chord(Action::DockAsks)));
    world.settle();
    assert!(
        has(&world, "asks.sheet"),
        "the Asks chord hands the keys back, Asks stays"
    );
    letter(&mut world, "y");
    assert_eq!(
        typed(&world, "rt-1"),
        "xpé\t\u{1b}",
        "the question holds the keys again"
    );

    super::asks::scroll_to(&mut world, "asks.command.1.open");
    click(&mut world, "asks.command.1.open");
    let sent = spawns(&world);
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1]["placement"]["ask_command"], 2);
    assert_eq!(sent[1]["typed"], "ls -la");
    assert!(has(&world, "asks.panel.tab.1"));

    click(&mut world, "asks.command.0.open");
    assert_eq!(
        spawns(&world).len(),
        2,
        "a command already open shows its terminal again"
    );
    assert_eq!(slots(&world, "rt-1"), 1);

    click(&mut world, "asks.panel.move");
    let moved = world.daemon.sent_of("desktop_show_session");
    assert_eq!(moved.len(), 1);
    assert_eq!(moved[0]["session_id"], session.as_str());
    assert_eq!(
        slots(&world, "rt-1"),
        0,
        "its tab goes at once\n{}",
        world.screen()
    );
}

#[test]
fn a_restarted_app_shows_an_asks_held_shells_in_its_panel_and_streams_only_the_shown_asks() {
    let mut state = far_state();
    let later = Ask {
        id: "a-later".into(),
        subject: "Check the later shop".into(),
        created_at: super::queue::ago(1),
        ..asked()
    };
    let sessions = state.sessions.get_or_insert_default();
    sessions.push(shell("held", "/srv/shop"));
    sessions.push(shell("other", "/srv/shop"));
    state.terminal_bindings = Some(vec![
        held("held", "rt-a"),
        TerminalBinding {
            ask_id: Some("a-later".into()),
            ..held("other", "rt-b")
        },
    ]);
    let mut world = start_with(state, vec![asked(), later]);
    let attached = |world: &World| -> Vec<String> {
        (world.daemon.sent_of("attach_session").iter())
            .map(|r| r["id"].as_str().unwrap_or_default().to_owned())
            .collect()
    };
    let detached = |world: &World| -> Vec<String> {
        (world.daemon.sent_of("detach_session").iter())
            .map(|r| r["id"].as_str().unwrap_or_default().to_owned())
            .collect()
    };
    open_sheet(&mut world);
    let (first, second, other) = match name(&world, "asks.ask").as_str() {
        "Check the shop" => ("rt-a", "rt-b", "a-later"),
        _ => ("rt-b", "rt-a", ASK),
    };
    assert!(has(&world, "asks.panel.tab.0"), "{}", world.screen());
    assert_eq!(slots(&world, first), 1, "{}", world.screen());
    assert_eq!(
        attached(&world),
        [first],
        "the shown ask's shell attaches as Asks opens"
    );

    click(&mut world, &format!("asks.row.{other}"));
    assert_eq!(
        attached(&world),
        [first, second],
        "showing the other ask attaches its shell"
    );
    assert_eq!(
        detached(&world),
        [first],
        "and lets go of the shell no longer on screen"
    );

    world.gesture(|app| app.key(chord(Action::DockAsks)));
    world.settle();
    assert_eq!(
        detached(&world),
        [first, second],
        "closing Asks lets go of the last one"
    );
}

#[test]
fn send_says_it_stops_a_command_that_ran_before_its_terminal_attached() {
    let mut state = far_state();
    (state.sessions.get_or_insert_default()).push(shell("held", "/srv/shop"));
    state.terminal_bindings = Some(vec![held("held", "rt-a")]);
    let mut world = start_on(state, vec![asked()], &[]);
    (world.daemon).answer_in_turn("attach_session", [Answer::Hold]);
    open_sheet(&mut world);
    assert!(
        !name(&world, "asks.send").starts_with("Send and stop"),
        "{}",
        world.screen()
    );

    let request = world.daemon.sent_of("attach_session")[0].clone();
    let mut vt = Vt::new(80, 24);
    vt.write(b"$ make check\r\n");
    let snapshot = vt.snapshot().expect("a screen at rest encodes");
    world.daemon.reply_to(
        &request,
        AttachResultMessage {
            id: attn_protocol::TerminalID::new("rt-a"),
            success: true,
            running: Some(true),
            cols: Some(80),
            rows: Some(24),
            last_seq: Some(1),
            snapshot: Some(AttachSnapshot {
                blocks: Some(vec![AttachBlock {
                    id: 1,
                    pending: true,
                    prompt_row: 0,
                    input_row: Some(0),
                    input_col: Some(2),
                    output_start_row: Some(1),
                    end_row: None,
                    command: Some("make check".into()),
                    exit_code: None,
                }]),
                cols: 80,
                rows: 24,
                format: Some(SNAPSHOT_FORMAT.into()),
                snapshot_b64: base64::engine::general_purpose::STANDARD.encode(snapshot),
                ..AttachSnapshot::default()
            }),
            ..AttachResultMessage::new()
        },
    );
    world.settle();
    assert!(
        name(&world, "asks.send").starts_with("Send and stop"),
        "{}",
        world.screen()
    );
}

#[test]
fn a_command_whose_shell_the_home_refused_opens_a_new_one_when_pressed_again() {
    let mut world = start(far_state());
    world.daemon.on("spawn_session", |_| {
        serde_json::json!({
            "event": "command_error",
            "cmd": "spawn_session",
            "success": false,
            "error": "far is offline",
        })
    });
    open_sheet(&mut world);
    letter(&mut world, "t");
    world.settle();
    assert_eq!(
        name(&world, "asks.panel.note"),
        "Could not open the terminal: far is offline"
    );

    world.gesture(|app| app.key(chord(Action::DockAsks)));
    world.settle();
    assert!(
        has(&world, "asks.sheet"),
        "the Asks chord gives the keys back to the question"
    );
    letter(&mut world, "t");
    world.settle();
    let sent = spawns(&world);
    assert_eq!(sent.len(), 2, "pressing it again asks for a new shell");
    assert_ne!(sent[0]["id"], sent[1]["id"]);
    assert!(
        !has(&world, "asks.panel.tab.1"),
        "the refused tab gives way to the new one\n{}",
        world.screen()
    );
}

#[test]
fn a_command_whose_shell_is_still_open_elsewhere_shows_that_shell_and_asks_for_no_other() {
    let mut world = start(far_state());
    world.daemon.on("spawn_session", |request| {
        serde_json::json!({
            "event": "spawn_result",
            "id": request["id"].clone(),
            "success": true,
            "shown": "opened-on-the-phone",
        })
    });
    open_sheet(&mut world);
    for session in ["opened-on-the-phone", "another-shell"] {
        world.daemon.emit(SessionRegisteredMessage {
            session: shell(session, "/srv/far"),
            ..SessionRegisteredMessage::new()
        });
    }
    world.daemon.emit(TerminalBindingsUpdatedMessage {
        terminal_bindings: vec![
            held("opened-on-the-phone", "rt-9"),
            held("another-shell", "rt-10"),
        ],
        ..TerminalBindingsUpdatedMessage::new()
    });
    world.settle();
    letter(&mut world, "t");
    world.settle();
    assert!(
        has(&world, "asks.panel.tab.1") && !has(&world, "asks.panel.tab.2"),
        "the shell the home names takes the place of the one asked for\n{}",
        world.screen()
    );
    assert!(
        has(&world, "terminal.rt-9") && !has(&world, "terminal.rt-10"),
        "the panel shows the shell the home named\n{}",
        world.screen()
    );

    world.gesture(|app| app.key(chord(Action::DockAsks)));
    world.settle();
    letter(&mut world, "t");
    world.settle();
    assert_eq!(
        spawns(&world).len(),
        1,
        "pressing it again shows the open shell and asks the home for nothing"
    );
}

fn assert_asks_at_rest(world: &mut World) {
    world.advance(std::time::Duration::from_secs(2));
    let wake = world
        .runtime()
        .wake_deadline()
        .map(|at| at - world.now().as_secs_f64());
    assert!(
        !world.runtime().animating && wake.is_none_or(|s| s > 25.0),
        "Asks repaints while idle: animating={} wake={wake:?}",
        world.runtime().animating
    );
}

fn scroll_ask_to_top(world: &mut World, key: &str) {
    let [x, y, w, h] = world.rect("asks.ask");
    for _ in 0..20 {
        let [_, top, _, _] = world.rect(key);
        if top >= y {
            return;
        }
        let at = ((x + w / 2.0) as f32, (y + h / 2.0) as f32);
        world.gesture(|app| {
            app.runtime.pointer_move(at.0, at.1);
            app.runtime.wheel(at.0, at.1, 200.0);
        });
    }
}

#[test]
fn leaving_a_terminal_tab_by_stepping_opening_a_seed_or_shell_exit_hands_keys_back_to_asks() {
    let mut state = far_state();
    let seed = super::garden::seed("s-abc", "Ship it");
    state.seeds = Some(vec![seed.clone()]);
    let mut asked = asked();
    asked.parts[0] = question("q1", "one", "Ship it?", &["Yes", "No"]);
    asked.seed_id = Some("s-abc".into());
    asked.seed_slug = Some("s-abc".into());
    let mut world = start_with(state, vec![asked]);
    let held_seed = seed.clone();
    world.daemon.on("seed_document_get", move |r| {
        super::garden::document_reply(r, Some(held_seed.clone()))
    });
    open_sheet(&mut world);

    click(&mut world, "asks.open-seed");
    assert!(has(&world, "asks.panel.tab.0"));
    click(&mut world, "asks.command.0.open");
    let first = spawns(&world)[0]["id"].as_str().unwrap().to_owned();
    bound(&mut world, &first, "/srv/shop", "rt-1");

    let next_tab = attn_testkit::key_event(&rune::Chord::parse("mod+shift+]").unwrap());
    world.gesture(|app| app.key(next_tab.clone()));
    world.settle();
    letter(&mut world, "1");
    assert!(
        super::asks::checked(&world, "asks.q.q1.choice.0"),
        "stepping off a terminal tab must return focus to Asks"
    );
    assert_eq!(typed(&world, "rt-1"), "");

    world.gesture(|app| app.key(next_tab.clone()));
    world.settle();
    letter(&mut world, "2");
    assert_eq!(
        typed(&world, "rt-1"),
        "2",
        "stepping to a terminal tab gives that terminal the keys"
    );
    assert!(super::asks::checked(&world, "asks.q.q1.choice.0"));

    scroll_ask_to_top(&mut world, "asks.open-seed");
    click(&mut world, "asks.open-seed");
    assert_eq!(
        world
            .screen()
            .get(Target::key("asks.panel.tab.0"))
            .value
            .as_deref(),
        Some("current"),
        "asks.open-seed switched panel back to seed tab"
    );
    letter(&mut world, "2");
    assert!(
        super::asks::checked(&world, "asks.q.q1.choice.1"),
        "panel::open onto a non-terminal tab must return focus to Asks"
    );

    world.gesture(|app| app.key(next_tab.clone()));
    world.settle();
    click(&mut world, "asks.close");
    open_sheet(&mut world);
    letter(&mut world, "1");
    assert!(
        super::asks::checked(&world, "asks.q.q1.choice.0"),
        "closing and reopening Asks must clear panel.keys"
    );
    assert_eq!(typed(&world, "rt-1"), "2");

    click(&mut world, "terminal.rt-1");
    world.daemon.emit(TerminalBindingsUpdatedMessage {
        terminal_bindings: vec![],
        ..TerminalBindingsUpdatedMessage::new()
    });
    world.settle();
    letter(&mut world, "2");
    assert!(
        super::asks::checked(&world, "asks.q.q1.choice.1"),
        "shell exit removing the terminal tab must return focus to Asks"
    );
    assert_eq!(typed(&world, "rt-1"), "2");
    assert_asks_at_rest(&mut world);
}

#[test]
fn terminal_tab_chords_move_the_keys_and_work_from_a_text_field_and_snooze_gates_terminal_keys() {
    let mut world = start(far_state());
    open_sheet(&mut world);
    letter(&mut world, "t");
    let first = spawns(&world)[0]["id"].as_str().unwrap().to_owned();
    bound(&mut world, &first, "/srv/shop", "rt-1");
    world.gesture(|app| app.key(chord(Action::DockAsks)));
    world.settle();
    super::asks::scroll_to(&mut world, "asks.command.1.open");
    click(&mut world, "asks.command.1.open");
    let second = spawns(&world)[1]["id"].as_str().unwrap().to_owned();
    world.daemon.emit(SessionRegisteredMessage {
        session: shell(&second, "/far/agent"),
        ..SessionRegisteredMessage::new()
    });
    world.daemon.emit(TerminalBindingsUpdatedMessage {
        terminal_bindings: vec![held(&first, "rt-1"), held(&second, "rt-2")],
        ..TerminalBindingsUpdatedMessage::new()
    });
    world.settle();

    world.gesture(|app| app.type_text("b"));
    world.settle();
    assert_eq!(typed(&world, "rt-2"), "b");

    let prev_tab = attn_testkit::key_event(&rune::Chord::parse("mod+shift+[").unwrap());
    world.gesture(|app| app.key(prev_tab));
    world.settle();
    world.gesture(|app| app.type_text("a"));
    world.settle();
    assert_eq!(
        typed(&world, "rt-1"),
        "a",
        "stepping between two terminal tabs routes keys to the newly shown terminal"
    );

    scroll_ask_to_top(&mut world, "asks.snooze");
    click(&mut world, "asks.snooze");
    assert!(
        world
            .screen()
            .find(Target::key("snooze.menu.snooze-menu"))
            .is_some(),
        "Snooze menu opened over Asks"
    );
    let menu = world.rect("snooze.menu.snooze-menu");
    world.gesture(|app| {
        let at = ((menu[0] + 12.0) as f32, (menu[1] + 10.0) as f32);
        app.runtime.pointer_move(at.0, at.1);
        app.runtime.pointer_down(at.0, at.1);
        app.runtime.pointer_up(at.0, at.1);
    });
    world.settle();
    world.gesture(|app| app.type_text("x"));
    world.settle();
    assert_eq!(
        typed(&world, "rt-1"),
        "a",
        "keys while Snooze covers Asks with no focused menu item must not leak into the ask terminal"
    );
    world.gesture(|app| app.press("Escape"));
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("snooze.menu.snooze-menu"))
            .is_none(),
        "Escape closed Snooze instead of being swallowed by the ask terminal"
    );
    assert_eq!(
        typed(&world, "rt-1"),
        "a",
        "Escape while Snooze was open did not leak into the ask terminal"
    );

    super::asks::add_note(&mut world);
    assert!(
        world
            .screen()
            .get(Target::key("asks.note.field"))
            .is("focused"),
        "note field holds focus"
    );
    let next_tab = attn_testkit::key_event(&rune::Chord::parse("mod+shift+]").unwrap());
    world.gesture(|app| app.key(next_tab));
    world.settle();
    assert_eq!(
        slots(&world, "rt-2"),
        1,
        "next tab chord switched panel tab while note field held focus"
    );

    let close_tab = attn_testkit::key_event(
        &rune::Chord::parse(if crate::wire::mac() {
            "mod+w"
        } else {
            "mod+shift+w"
        })
        .unwrap(),
    );
    world.gesture(|app| app.key(close_tab));
    world.settle();
    let ended = world.daemon.sent_of("unregister");
    assert_eq!(
        ended.len(),
        1,
        "close tab chord closed the terminal tab from a text field"
    );
    assert_eq!(ended[0]["id"], second.as_str());
    assert_asks_at_rest(&mut world);
}

#[test]
fn pressing_an_ask_terminals_tab_gives_it_the_keys_and_keeps_the_note_the_user_was_writing() {
    let mut world = start(far_state());
    let bind = |world: &mut World, held: Vec<TerminalBinding>| {
        for binding in &held {
            world.daemon.emit(SessionRegisteredMessage {
                session: shell(binding.session_id.as_str(), "/srv/shop"),
                ..SessionRegisteredMessage::new()
            });
        }
        world.daemon.emit(TerminalBindingsUpdatedMessage {
            terminal_bindings: held,
            ..TerminalBindingsUpdatedMessage::new()
        });
        world.settle();
    };
    let note = |world: &World| {
        let field = world.screen().get(Target::key("asks.note.field"));
        field.value.unwrap_or_default()
    };
    open_sheet(&mut world);
    super::asks::add_note(&mut world);
    world.gesture(|app| app.type_text("half"));
    bind(&mut world, vec![held("one", "rt-1"), held("two", "rt-2")]);
    world.gesture(|app| app.type_text(" a"));
    assert_eq!(
        note(&world),
        "half a",
        "a terminal that opens by itself leaves the keys with the note"
    );

    click(&mut world, "asks.panel.tab.1");
    world.gesture(|app| app.type_text("ls"));
    assert_eq!(typed(&world, "rt-2"), "ls");
    click(&mut world, "asks.panel.tab.0");
    world.gesture(|app| app.type_text("pwd"));
    assert_eq!(typed(&world, "rt-1"), "pwd");

    world.gesture(|app| app.key(chord(Action::DockAsks)));
    world.gesture(|app| app.type_text(" note"));
    assert_eq!(note(&world), "half a note");

    click(&mut world, "asks.panel.tab.0");
    world.gesture(|app| app.type_text("x"));
    assert_eq!(
        typed(&world, "rt-1"),
        "pwdx",
        "pressing the tab on screen gives its terminal the keys again"
    );
    assert_eq!(note(&world), "half a note");
    assert_asks_at_rest(&mut world);
}

#[test]
fn closing_a_starting_ask_shell_unregisters_it_when_its_binding_arrives_later() {
    let mut world = start(far_state());
    world
        .daemon
        .answer_in_turn("spawn_session", [attn_testkit::Answer::Hold]);
    open_sheet(&mut world);

    letter(&mut world, "t");
    let session = spawns(&world)[0]["id"].as_str().unwrap().to_owned();
    click(&mut world, "asks.panel.close-tab");
    assert!(!has(&world, "asks.panel"));
    let unregisters_before = world.daemon.sent_of("unregister").len();
    bound(&mut world, &session, "/srv/shop", "rt-late");
    assert!(
        !has(&world, "asks.panel"),
        "a closed starting shell must not reappear when its binding arrives late"
    );
    let unregisters = world.daemon.sent_of("unregister");
    assert!(
        unregisters.len() > unregisters_before
            && unregisters.last().unwrap()["id"] == session.as_str(),
        "late binding for a closed starting shell must be unregistered: {unregisters:?}"
    );
    assert_asks_at_rest(&mut world);
}

#[test]
fn cmd_clicking_a_markdown_link_in_an_ask_shell_shows_the_shells_file_in_a_tab() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("NOTES.md"), "# Notes\n").unwrap();
    let root = dir.path().to_str().unwrap().to_owned();

    let mut local_ask = ask(
        ASK,
        "api",
        "Check local notes",
        5,
        vec![
            question("q1", "single", "Ship it?", &["Yes", "No"]),
            prose(&format!("Run:\n\n```sh mac:{root}\nls\n```\n")),
        ],
    );
    local_ask.base_dir = root.clone();
    local_ask.host = Some("mac".into());
    local_ask.cwd = Some(root.clone().into());
    local_ask.references = Some(vec![AskReference {
        kind: attn_protocol::AskReferenceKind::Command,
        text: format!("mac:{root}"),
        host: Some("mac".into()),
        path: root.clone(),
        line: 3,
    }]);

    let mut state = one_desktop(vec![Session {
        host: Some("mac".into()),
        directory: root.clone().into(),
        ..api_working()
    }]);
    state.settings = Some(
        [("asks_enabled".to_owned(), "true".to_owned())]
            .into_iter()
            .collect(),
    );
    state.asks = Some(vec![local_ask]);
    state.outposts = Some(vec![OutpostInfo {
        id: "mac".into(),
        name: "mac".into(),
        destination: "mac".into(),
        state: attn_protocol::OutpostState::Connected,
        reach: attn_protocol::OutpostReach::Reachable,
        ..OutpostInfo::default()
    }]);
    let daemon = attn_testkit::Daemon::scripted()
        .state(state)
        .relaying_to("mac", "oma");
    let machine = attn_testkit::Daemon::of_this_machine(&daemon).state(InitialStateMessage {
        protocol_version: Some(attn_protocol::PROTOCOL_VERSION.into()),
        daemon_instance_id: Some("mac-daemon".into()),
        ..InitialStateMessage::new()
    });
    machine.on("attach_session", |r| {
        message(AttachResultMessage {
            id: attn_protocol::TerminalID::new(r["id"].as_str().unwrap()),
            success: true,
            running: Some(true),
            ..AttachResultMessage::new()
        })
    });
    let mut world = World::start_relaying(daemon, machine, attn_testkit::VIEWPORT);
    open_sheet(&mut world);
    letter(&mut world, "t");
    let session = spawns(&world)[0]["id"].as_str().unwrap().to_owned();
    world.daemon.emit(SessionRegisteredMessage {
        session: Session {
            host: Some("mac".into()),
            ..shell(&session, &root)
        },
        ..SessionRegisteredMessage::new()
    });
    world.daemon.emit(TerminalBindingsUpdatedMessage {
        terminal_bindings: vec![held(&session, "rt-1")],
        ..TerminalBindingsUpdatedMessage::new()
    });
    world.settle();
    world
        .machine
        .as_ref()
        .unwrap()
        .emit_frame(output_frame_to("rt-1", 1, b"see NOTES.md\r\n"));
    world.settle();

    let (rect, _) =
        (world.runtime().presented("terminal.rt-1")).expect("the panel draws the shell");
    let metrics = Metrics::of(FONT_SIZE);
    let link_at = (
        rect[0] + 6.5 * metrics.cell_w,
        rect[1] + 0.5 * metrics.cell_h,
    );
    let mods = rune::Mods {
        logo: crate::wire::mac(),
        cmd: true,
        ctrl: !crate::wire::mac(),
        ..rune::Mods::default()
    };
    world.gesture(|app| {
        app.runtime
            .physical_input(rune::PhysicalInput::Modifiers(mods));
    });
    world.gesture(|app| {
        app.runtime.pointer_move(link_at.0, link_at.1);
        app.runtime.pointer_down(link_at.0, link_at.1);
        app.runtime.pointer_up(link_at.0, link_at.1);
    });
    world.gesture(|app| {
        app.runtime
            .physical_input(rune::PhysicalInput::Modifiers(rune::Mods::default()));
    });
    world.settle();

    let read = world.daemon.sent_of("tile_document_read");
    assert_eq!(read.len(), 1, "the file shows in a tab beside the question");
    assert_eq!(
        (&read[0]["path"], &read[0]["host"]),
        (
            &serde_json::json!(format!("{root}/NOTES.md")),
            &serde_json::json!("mac")
        ),
        "the file is the one on the shell's machine"
    );
    assert!(world.daemon.sent_of("open_markdown").is_empty());
    assert_asks_at_rest(&mut world);
}

#[test]
fn a_command_click_on_an_artifact_link_in_an_ask_shell_opens_it_in_the_panels_tab() {
    use super::browser::Asked;
    use attn_app::browser::PageId;

    let engine = super::browser::scripted();
    let mut world = start(far_state());
    world.daemon.name_artifact("art-m0qake", "layouts");
    world.daemon.publish_artifact("art-m0qake", 1);
    open_sheet(&mut world);
    letter(&mut world, "t");
    let session = spawns(&world)[0]["id"].as_str().unwrap().to_owned();
    bound(&mut world, &session, "/srv/shop", "rt-1");
    world.daemon.emit_frame(output_frame_to(
        "rt-1",
        1,
        b"see attn://artifact/art-m0qake#b\r\n",
    ));
    world.settle();

    let (rect, _) =
        (world.runtime().presented("terminal.rt-1")).expect("the panel draws the shell");
    let metrics = Metrics::of(FONT_SIZE);
    let (x, y) = (
        rect[0] + 10.5 * metrics.cell_w,
        rect[1] + 0.5 * metrics.cell_h,
    );
    let mods = rune::Mods {
        logo: crate::wire::mac(),
        cmd: true,
        ctrl: !crate::wire::mac(),
        ..rune::Mods::default()
    };
    world.advance(std::time::Duration::from_secs(1));
    world.gesture(|app| {
        app.runtime
            .physical_input(rune::PhysicalInput::Modifiers(mods))
    });
    world.gesture(|app| {
        app.runtime.pointer_move(x, y);
        app.runtime.pointer_down(x, y);
        app.runtime.pointer_up(x, y);
    });
    world.gesture(|app| {
        app.runtime
            .physical_input(rune::PhysicalInput::Modifiers(rune::Mods::default()))
    });
    world.settle();

    assert!(
        (engine.of(&PageId::Asks)).contains(&Asked::Open("attn-artifact://art-m0qake/#b".into())),
        "the panel's page opens the artifact: {:?}",
        engine.of(&PageId::Asks)
    );
    assert!(
        world.daemon.sent_of("desktop_dock_tile").is_empty(),
        "no tile"
    );
    assert!(world.opened_links().is_empty(), "no system browser");
}

const DRAWS_THE_ASK: &str = r#"
local ui = require("@rune/ui")
return {
	render = function()
		return ui.col({}, { ui.ask({ key = "choice.ask", ask = "a-far" }) })
	end,
}
"#;

pub(super) fn in_the_part(key: &str) -> String {
    format!("choice.ask/{ASK}.{key}")
}

/// The ask [`drawing_the_ask`] draws: its commands, and a question to write an answer to.
pub(super) fn the_drawn_ask() -> Ask {
    let mut drawn = asked();
    drawn
        .parts
        .push(question("q2", "text", "Anything else?", &[]));
    drawn
}

/// The desktop with the tile that draws the ask: docked, or popped out to `window`.
pub(super) fn drawing_state(window: Option<serde_json::Value>) -> InitialStateMessage {
    let mut drawing = tile("choice-tile", "module");
    drawing["tile_params"] = json!(json!({"module": "helper", "screen": "choice"}).to_string());
    let docked = window.is_none();
    if let Some(window) = window {
        drawing["window"] = window;
    }
    let mut state = far_state();
    if docked {
        state.desktops.as_mut().unwrap()[0].active_pane_id = "choice-tile".into();
    }
    state.desktops.as_mut().unwrap()[0].tree_json = row([pane("p0"), drawing]).to_string();
    state
}

/// The person docks the popped-out tile back: the home sends the desktop without its window.
pub(super) fn dock_back(world: &mut World) {
    let state = drawing_state(None);
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: state.profiles.unwrap().remove(0),
        desktops: state.desktops.unwrap(),
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
}

/// A tile whose module screen draws `drawn` with `ui.ask`: docked, or popped out to `window`.
fn drawing_the_ask(window: Option<serde_json::Value>, drawn: Ask, others: Vec<Ask>) -> World {
    let state = drawing_state(window);
    let asks = std::iter::once(drawn).chain(others).collect();
    let mut world = attaching(start_on(state, asks, &[]));
    draw_the_ask(&mut world);
    world
}

/// The home sends the module whose screen draws the ask in the tile of [`drawing_state`].
pub(super) fn draw_the_ask(world: &mut World) {
    world.daemon.emit(ModuleSourceEvent {
        module: "helper".into(),
        title: "Choice".into(),
        profile_id: ProfileID::new("work"),
        version: 1,
        files: BTreeMap::from([("choice.luau".to_owned(), DRAWS_THE_ASK.to_owned())]),
        screens: vec![ModuleScreen {
            name: "choice".into(),
            place: attn_protocol::ModulePlace::Tile,
            script: Some("choice.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    });
    world.settle();
}

/// The popped-out drawing of `drawn`, and its window's key.
pub(super) fn popped_out_drawing(drawn: Ask, others: Vec<Ask>) -> (World, String) {
    let bounds = json!({"x": 10.0, "y": 20.0, "width": 700.0, "height": 900.0});
    let world = drawing_the_ask(Some(bounds), drawn, others);
    let window = world.tile_windows()[0].key.clone();
    (world, window)
}

fn run_in_window(world: &mut World, window: &str) {
    let run = in_the_part("asks.command.0.open");
    world.tile_gesture(window, |app| app.click(Target::key(run)));
}

#[test]
fn run_on_an_ask_drawn_in_the_main_window_opens_the_command_in_the_asks_panel() {
    let mut world = drawing_the_ask(None, the_drawn_ask(), vec![]);
    world.resize((1400.0, 1100.0));
    world.open_desktop();
    click(&mut world, &in_the_part("asks.command.0.open"));
    assert!(has(&world, "asks.panel.tab.0"));
    let spawned = spawns(&world);
    assert_eq!(spawned[0]["placement"]["ask_id"], ASK);

    bound(
        &mut world,
        spawned[0]["id"].as_str().unwrap(),
        "/srv/shop",
        "rt-1",
    );
    world.gesture(|app| app.type_text("ls"));
    assert_eq!(typed(&world, "rt-1"), "ls", "the command has the keyboard");
}

#[test]
fn run_in_a_popped_out_window_opens_the_command_in_the_main_windows_asks_panel() {
    let (mut world, window) = popped_out_drawing(the_drawn_ask(), vec![]);
    assert!(!has(&world, "asks.ask"));

    run_in_window(&mut world, &window);
    assert!(has(&world, "asks.panel.tab.0"));
    let sent = spawns(&world);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["placement"]["ask_id"], ASK);
    assert_eq!(sent[0]["placement"]["ask_command"], 1);

    let field = in_the_part("asks.q.q2.text.field");
    world.tile_gesture(&window, |app| app.click(Target::key(field.clone())));
    world.tile_gesture(&window, |app| app.type_text("Back soon"));
    let written = world.tile_screen(&window).get(Target::key(field)).value;
    assert_eq!(written.as_deref(), Some("Back soon"));
}

#[test]
fn run_in_a_popped_out_window_turns_an_open_asks_panel_to_the_commands_ask() {
    let other = ask(
        "a-other",
        "api",
        "Something else",
        1,
        vec![question("q1", "single", "Which one?", &["This", "That"])],
    );
    let (mut world, window) = popped_out_drawing(the_drawn_ask(), vec![other]);
    open_sheet(&mut world);
    click(&mut world, "asks.row.a-other");
    assert_eq!(name(&world, "asks.subject"), "Something else");

    run_in_window(&mut world, &window);
    assert_eq!(name(&world, "asks.subject"), "Check the shop");
    assert!(has(&world, "asks.panel.tab.0"));
    assert_eq!(spawns(&world)[0]["placement"]["ask_id"], ASK);
}

#[test]
fn the_ask_mark_of_a_popped_out_window_opens_its_ask_in_the_main_window() {
    let mut popped = pane("p0");
    popped["window"] = json!({"x": 10.0, "y": 20.0, "width": 900.0, "height": 600.0});
    let mut state = far_state();
    state.desktops.as_mut().unwrap()[0].tree_json = popped.to_string();
    let mut world = start(state);
    let window = world.tile_windows()[0].key.clone();
    assert!(!has(&world, "asks.ask"));

    world.tile_gesture(&window, |app| app.click(Target::key("tile.p0.ask")));
    assert_eq!(name(&world, "asks.subject"), "Check the shop");
}
