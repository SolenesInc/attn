//! The commands an ask offers open in terminals the ask holds, drawn in its panel.

use attn_app::Action;
use attn_protocol::{
    Ask, AskReference, AttachResultMessage, InitialStateMessage, OutpostInfo, Session,
    SessionRegisteredMessage, TerminalBinding, TerminalBindingsUpdatedMessage,
};
use attn_term::{FONT_SIZE, Metrics};
use attn_testkit::{Target, World, message};
use rune::Ime;

use super::asks::{
    api_working, ask, click, has, letter, name, open_sheet, prose, question, start_on,
};
use super::queue::one_desktop;
use super::sidebar::chord;
use super::terminal::output_frame_to;
use super::terminal_blocks::ran;
use super::terminal_view::{copied, copy_command_key, copy_key, paste_key};

const ASK: &str = "a-far";

fn command_key(n: usize) -> String {
    format!("asks.command.{n}")
}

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
        kind: "command".into(),
        text: "far:/srv/shop".into(),
        host: Some("host-1".into()),
        path: "/srv/shop".into(),
        line: 3,
    }]);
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
        state: "connected".into(),
        reach: "reachable".into(),
        ..OutpostInfo::default()
    }]);
    state
}

fn start(state: InitialStateMessage) -> World {
    start_with(state, vec![asked()])
}

fn start_with(state: InitialStateMessage, asks: Vec<Ask>) -> World {
    let world = start_on(state, asks, &[]);
    world.daemon.on("attach_session", |r| {
        message(AttachResultMessage {
            id: r["id"].as_str().unwrap().into(),
            success: true,
            running: Some(true),
            ..AttachResultMessage::new()
        })
    });
    world
}

fn shell(id: &str, directory: &str) -> Session {
    Session {
        id: id.into(),
        label: id.into(),
        agent: "shell".into(),
        state: "idle".into(),
        directory: directory.into(),
        host: Some("host-1".into()),
        profile_id: "work".into(),
        ..Session::default()
    }
}

fn held(session: &str, terminal: &str) -> TerminalBinding {
    TerminalBinding {
        ask_id: Some(ASK.into()),
        move_check: None,
        chat_sign_in: None,
        session_id: session.into(),
        terminal_id: terminal.into(),
    }
}

/// The home answers a spawn into the ask: the shell's session, then the ask's binding to it.
fn bound(world: &mut World, session: &str, directory: &str, terminal: &str) {
    world.daemon.emit(SessionRegisteredMessage {
        session: shell(session, directory),
        ..SessionRegisteredMessage::new()
    });
    world.daemon.emit(TerminalBindingsUpdatedMessage {
        terminal_bindings: vec![held(session, terminal)],
        ..TerminalBindingsUpdatedMessage::new()
    });
    world.settle();
}

fn spawns(world: &World) -> Vec<serde_json::Value> {
    world.daemon.sent_of("spawn_session")
}

fn slots(world: &World, terminal: &str) -> usize {
    world
        .screen()
        .all(Target::key(format!("terminal.{terminal}")))
        .len()
}

fn typed(world: &World, terminal: &str) -> String {
    (world.daemon.sent_of("pty_input").iter())
        .filter(|r| r["id"] == terminal)
        .map(|r| r["data"].as_str().unwrap_or_default().to_owned())
        .collect()
}

#[test]
fn a_command_opens_in_a_terminal_the_ask_holds_where_its_block_names_typed_and_holding_the_keys() {
    let mut world = start(far_state());
    open_sheet(&mut world);
    assert_eq!(name(&world, "asks.command.0.place"), "far · /srv/shop");
    assert_eq!(
        name(&world, "asks.command.1.place"),
        "far · /far/agent",
        "a block with no address runs at the ask's place"
    );

    letter(&mut world, "t");
    let sent = spawns(&world);
    assert_eq!(sent.len(), 1, "t opens the first command");
    let spawn = &sent[0];
    assert_eq!(spawn["agent"], "shell");
    assert_eq!(spawn["host"], "host-1");
    assert_eq!(spawn["cwd"], "/srv/shop");
    assert_eq!(spawn["typed"], "make check");
    assert_eq!(spawn["placement"]["ask_id"], ASK);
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

    click(&mut world, "asks.command.1.open");
    let sent = spawns(&world);
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1]["cwd"], "/far/agent");
    assert_eq!(sent[1]["typed"], "ls -la");
    assert!(has(&world, "asks.panel.tab.1"));

    click(&mut world, "asks.command.0.open");
    assert_eq!(
        spawns(&world).len(),
        2,
        "a command already open shows its terminal again"
    );
    assert_eq!(slots(&world, "rt-1"), 1);
}

#[test]
fn the_send_button_reads_send_and_stop_and_the_tab_works_while_a_command_runs_in_an_ask_terminal() {
    let tab = |world: &World| {
        let tab = world.screen().get(Target::key("asks.panel.tab.0"));
        (tab.role, tab.value.unwrap_or_default())
    };
    let mut world = start(far_state());
    open_sheet(&mut world);
    letter(&mut world, "t");
    let session = spawns(&world)[0]["id"].as_str().unwrap().to_owned();
    bound(&mut world, &session, "/srv/shop", "rt-1");
    assert!(
        name(&world, "asks.send").starts_with("Send "),
        "{}",
        name(&world, "asks.send")
    );
    assert!(!name(&world, "asks.send").contains("stop"));
    assert_eq!(tab(&world), ("button".into(), "current".into()));

    world.daemon.emit_frame(output_frame_to(
        "rt-1",
        1,
        b"\x1b]133;A\x07$ \x1b]133;B\x07make check\r\n\x1b]133;C\x07running\r\n",
    ));
    world.settle();
    assert!(
        name(&world, "asks.send").starts_with("Send and stop"),
        "{}",
        name(&world, "asks.send")
    );
    assert_eq!(tab(&world).1, "current, running a command");

    world.daemon.emit_frame(output_frame_to(
        "rt-1",
        2,
        b"\x1b]133;D;0\x07\x1b]133;A\x07$ ",
    ));
    world.settle();
    assert!(
        !name(&world, "asks.send").contains("stop"),
        "{}",
        name(&world, "asks.send")
    );
    assert_eq!(tab(&world).1, "current");
}

#[test]
fn move_to_desktop_asks_the_home_to_give_the_shell_a_tile_and_its_tab_goes() {
    let mut world = start(far_state());
    open_sheet(&mut world);
    letter(&mut world, "t");
    let session = spawns(&world)[0]["id"].as_str().unwrap().to_owned();
    bound(&mut world, &session, "/srv/shop", "rt-1");

    click(&mut world, "asks.panel.move");
    let moved = world.daemon.sent_of("desktop_show_session");
    assert_eq!(moved.len(), 1);
    assert_eq!(moved[0]["session_id"], session.as_str());
    assert!(
        !has(&world, "asks.panel"),
        "the tab goes at once\n{}",
        world.screen()
    );
}

#[test]
fn closing_a_terminal_tab_ends_its_shell() {
    let mut world = start(far_state());
    open_sheet(&mut world);
    letter(&mut world, "t");
    let session = spawns(&world)[0]["id"].as_str().unwrap().to_owned();
    bound(&mut world, &session, "/srv/shop", "rt-1");

    click(&mut world, "asks.panel.close-tab");
    let ended = world.daemon.sent_of("unregister");
    assert_eq!(ended.len(), 1);
    assert_eq!(ended[0]["id"], session.as_str());
    assert!(!has(&world, "asks.panel"));
}

#[test]
fn a_restarted_app_shows_the_terminals_an_ask_holds_in_its_panel() {
    let mut state = far_state();
    state
        .sessions
        .get_or_insert_default()
        .push(shell("held", "/srv/shop"));
    state.terminal_bindings = Some(vec![held("held", "rt-9")]);
    let mut world = start(state);
    open_sheet(&mut world);
    assert!(has(&world, "asks.panel.tab.0"), "{}", world.screen());
    assert_eq!(slots(&world, "rt-9"), 1, "{}", world.screen());
    assert!(
        world
            .daemon
            .sent_of("attach_session")
            .iter()
            .any(|r| r["id"] == "rt-9"),
        "the shell attaches as Asks opens"
    );
}

#[test]
fn the_panel_is_a_column_of_asks_its_header_and_terminal_footer_on_the_question_s_rules() {
    for (window, beside_rail) in [((1600.0, 1000.0), true), ((1280.0, 800.0), false)] {
        let mut state = far_state();
        state
            .sessions
            .get_or_insert_default()
            .push(shell(
                "held",
                "/srv/a-very-long-folder-name-that-runs-past-the-panel-footer/and-on-into-another-long-folder/and-a-third-one-for-good-measure",
            ));
        state.terminal_bindings = Some(vec![held("held", "rt-9")]);
        let mut world = start(state);
        world.resize(window);
        open_sheet(&mut world);
        let question = if beside_rail {
            "asks.reading"
        } else {
            "asks.rail"
        };
        let bottom = |r: [f64; 4]| r[1] + r[3];
        let panel = world.rect("asks.panel");
        let header = world.rect("asks.panel.header");
        let footer = world.rect("asks.panel.actions");
        let terminal = world.rect("terminal.rt-9");
        assert_eq!(
            bottom(header),
            bottom(world.rect(&format!("{question}.header"))),
            "the header rules on one line in a {window:?} window"
        );
        assert_eq!(
            footer[1],
            world.rect(&format!("{question}.actions"))[1],
            "the terminal's footer on the Send footer's rule in a {window:?} window"
        );
        assert_eq!(
            bottom(footer),
            bottom(panel),
            "the footer at the panel's foot"
        );
        if !beside_rail {
            let list = world.rect("asks.rail.top");
            assert_eq!(
                list[0] + list[2],
                panel[0],
                "the list's rule stops at the panel's divider"
            );
        }
        assert!(
            terminal[0] > panel[0]
                && terminal[0] + terminal[2] < panel[0] + panel[2]
                && terminal[1] > bottom(header)
                && bottom(terminal) < footer[1],
            "the terminal {terminal:?} inside the panel {panel:?}, between its header {header:?} and footer {footer:?}"
        );
    }
}

#[test]
fn only_the_shells_of_the_ask_on_screen_stream_to_the_app() {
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
fn the_terminals_copy_keys_copy_from_a_shell_in_the_panel_and_never_reach_it() {
    let mut world = start(far_state());
    open_sheet(&mut world);
    letter(&mut world, "t");
    let session = spawns(&world)[0]["id"].as_str().unwrap().to_owned();
    bound(&mut world, &session, "/srv/shop", "rt-1");
    world
        .daemon
        .emit_frame(output_frame_to("rt-1", 1, &ran("make check", "ok\r\n")));
    world.settle();

    let (rect, _) =
        (world.runtime().presented("terminal.rt-1")).expect("the panel draws the shell");
    let metrics = Metrics::of(FONT_SIZE);
    let output_line = (
        rect[0] + 2.5 * metrics.cell_w,
        rect[1] + 1.5 * metrics.cell_h,
    );
    world.gesture(|app| app.click_at(output_line));
    world.gesture(|app| app.press(copy_key()));
    assert_eq!(copied(&mut world).as_deref(), Some("make check\nok"));
    world.gesture(|app| app.press(copy_command_key()));
    assert_eq!(copied(&mut world).as_deref(), Some("make check"));
    assert_eq!(typed(&world, "rt-1"), "", "the copy keys reach no shell");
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

/// An ask whose commands sit in a numbered list's first item, in a block quote and at the top
/// level, in that order, after a code block that is not a command.
fn nested() -> Ask {
    let mut asked = asked();
    asked.parts[1] = prose(
        "Read this first:\n\n```text\nnot a command\n```\n\n```Diff\n-old\n+new\n```\n\n1. Check the shop:\n\n   ```sh far:/srv/shop\n   make check\n   ```\n\n2. Then look around.\n\n> Or from the agent's folder:\n>\n> ```zsh\n> git status\n> ```\n\nThen list it:\n\n```bash\nls -la\n```\n",
    );
    asked
}

#[test]
fn commands_in_a_list_item_and_a_quote_open_in_terminals_the_ask_holds_like_one_at_the_top_level() {
    let mut world = start_with(far_state(), vec![nested()]);
    world.resize((1400.0, 1800.0));
    open_sheet(&mut world);
    let places: Vec<String> = (0..3)
        .map(|n| name(&world, &format!("asks.command.{n}.place")))
        .collect();
    assert_eq!(
        places,
        ["far · /srv/shop", "far · /far/agent", "far · /far/agent"],
        "{}",
        world.screen()
    );
    assert!(!has(&world, "asks.command.3"), "a text block is no command");
    let [list, quote, top] = [0, 1, 2].map(|n| world.rect(&command_key(n)));
    assert!(
        list[1] < quote[1] && quote[1] < top[1],
        "in document order: {list:?} {quote:?} {top:?}"
    );
    let screen = world.screen();
    let holds = |role: &str, n: usize| {
        (screen.descendants(Target::role(role)).iter())
            .any(|node| node.key.as_deref() == Some(command_key(n).as_str()))
    };
    assert_eq!(
        (
            screen.all(Target::role("list")).len(),
            screen.all(Target::role("list-item")).len()
        ),
        (1, 2),
        "the list keeps both its items around the command\n{screen}"
    );
    assert!(
        holds("list-item", 0),
        "the first command is in its list item\n{screen}"
    );
    assert!(
        holds("blockquote", 1),
        "the second is in its quote\n{screen}"
    );
    assert!(!holds("list-item", 2) && !holds("blockquote", 2));

    letter(&mut world, "t");
    let sent = spawns(&world);
    assert_eq!(sent.len(), 1, "t opens the first command, in the list item");
    assert_eq!(sent[0]["cwd"], "/srv/shop");
    assert_eq!(sent[0]["typed"], "make check");
    assert_eq!(sent[0]["placement"]["ask_id"], ASK);
    let session = sent[0]["id"].as_str().unwrap().to_owned();
    bound(&mut world, &session, "/srv/shop", "rt-1");
    assert_eq!(slots(&world, "rt-1"), 1, "{}", world.screen());

    world.gesture(|app| app.key(chord(Action::DockAsks)));
    world.settle();
    click(&mut world, "asks.command.1.open");
    click(&mut world, "asks.command.2.open");
    let sent = spawns(&world);
    assert_eq!(sent.len(), 3);
    assert_eq!(
        [&sent[1]["typed"], &sent[2]["typed"]],
        ["git status", "ls -la"]
    );
    assert!(sent.iter().all(|s| s["placement"]["ask_id"] == ASK));
    assert!(has(&world, "asks.panel.tab.2"), "{}", world.screen());
}

#[test]
fn t_opens_a_command_in_a_quote_when_it_is_the_ask_s_first() {
    let mut asked = asked();
    asked.parts[1] = prose("> Run it here:\n>\n> ```sh\n> git status\n> ```\n");
    let mut world = start_with(far_state(), vec![asked]);
    open_sheet(&mut world);
    assert_eq!(name(&world, "asks.command.0.place"), "far · /far/agent");
    letter(&mut world, "t");
    let sent = spawns(&world);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["typed"], "git status");
    assert_eq!(sent[0]["cwd"], "/far/agent");
}

#[test]
fn asks_panel_tab_shortcuts_work_while_an_asks_text_field_holds_focus() {
    let mut world = start(far_state());
    open_sheet(&mut world);
    letter(&mut world, "t");
    let first = spawns(&world)[0]["id"].as_str().unwrap().to_owned();
    bound(&mut world, &first, "/srv/shop", "rt-1");
    world.gesture(|app| app.key(chord(Action::DockAsks)));
    world.settle();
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

    world.gesture(|app| app.key(chord(Action::DockAsks)));
    world.settle();
    click(&mut world, "asks.note.add");
    assert!(
        world
            .screen()
            .get(Target::key("asks.note.field"))
            .is("focused"),
        "note field holds focus"
    );

    let prev_tab = attn_testkit::key_event(&rune::Chord::parse("mod+shift+[").unwrap());
    world.gesture(|app| app.key(prev_tab));
    world.settle();
    assert_eq!(
        slots(&world, "rt-1"),
        1,
        "previous tab chord switched panel tab while note field held focus"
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
    assert_eq!(ended[0]["id"], first.as_str());
    assert_asks_at_rest(&mut world);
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
    assert!(
        super::asks::checked(&world, "asks.q.q1.choice.1"),
        "panel.keys must stay cleared after stepping back to a terminal tab"
    );
    assert_eq!(typed(&world, "rt-1"), "");

    click(&mut world, "terminal.rt-1");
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
    letter(&mut world, "1");
    assert!(
        super::asks::checked(&world, "asks.q.q1.choice.0"),
        "panel::open onto a non-terminal tab must return focus to Asks"
    );

    world.gesture(|app| app.key(next_tab.clone()));
    world.settle();
    letter(&mut world, "2");
    assert!(
        super::asks::checked(&world, "asks.q.q1.choice.1"),
        "panel.keys must stay cleared after panel::open left the terminal tab"
    );
    assert_eq!(typed(&world, "rt-1"), "");

    click(&mut world, "terminal.rt-1");
    click(&mut world, "asks.close");
    open_sheet(&mut world);
    letter(&mut world, "1");
    assert!(
        super::asks::checked(&world, "asks.q.q1.choice.0"),
        "closing and reopening Asks must clear panel.keys"
    );
    assert_eq!(typed(&world, "rt-1"), "");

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
    assert_eq!(typed(&world, "rt-1"), "");
    assert_asks_at_rest(&mut world);
}

#[test]
fn switching_between_terminal_tabs_moves_keyboard_input_and_snooze_overlay_gates_terminal_keys() {
    let mut world = start(far_state());
    open_sheet(&mut world);
    letter(&mut world, "t");
    let first = spawns(&world)[0]["id"].as_str().unwrap().to_owned();
    bound(&mut world, &first, "/srv/shop", "rt-1");
    world.gesture(|app| app.key(chord(Action::DockAsks)));
    world.settle();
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
fn cmd_clicking_a_markdown_link_in_an_ask_shell_sends_the_shells_host_and_session() {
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
    local_ask.cwd = Some(root.clone());
    local_ask.references = Some(vec![AskReference {
        kind: "command".into(),
        text: format!("mac:{root}"),
        host: Some("mac".into()),
        path: root.clone(),
        line: 3,
    }]);

    let mut state = one_desktop(vec![Session {
        host: Some("mac".into()),
        directory: root.clone(),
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
        state: "connected".into(),
        reach: "reachable".into(),
        ..OutpostInfo::default()
    }]);
    let daemon = attn_testkit::Daemon::scripted()
        .state(state)
        .relaying_to("mac", "oma");
    daemon.on("open_markdown", |r| {
        serde_json::json!({
            "event": "open_markdown_result",
            "request_id": r["request_id"],
            "success": true,
            "path": r["path"],
            "desktop_id": "d1",
            "tile_id": "tile-notes",
        })
    });
    let machine = attn_testkit::Daemon::of_this_machine(&daemon).state(InitialStateMessage {
        protocol_version: Some(attn_protocol::PROTOCOL_VERSION.into()),
        daemon_instance_id: Some("mac-daemon".into()),
        ..InitialStateMessage::new()
    });
    machine.on("attach_session", |r| {
        message(AttachResultMessage {
            id: r["id"].as_str().unwrap().into(),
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

    let opened = world.daemon.sent_of("open_markdown");
    let notice = world
        .screen()
        .find(Target::key("notice.text"))
        .and_then(|n| n.name);
    let view = world.terminal_view("rt-1");
    let machine_sent = world.machine.as_ref().unwrap().sent();
    assert_eq!(
        opened.len(),
        1,
        "expected open_markdown: {opened:?}, notice={notice:?}, opened_links={:?}, machine_sent={machine_sent:?}, view={view:?}",
        world.opened_links()
    );
    assert_eq!(opened[0]["path"], format!("{root}/NOTES.md"));
    assert_eq!(
        opened[0]["host"], "mac",
        "Cmd-clicking a link in an ask shell must use the shell's host, not home (None)"
    );
    assert_eq!(opened[0]["session_id"], session.as_str());
    assert_asks_at_rest(&mut world);
}
