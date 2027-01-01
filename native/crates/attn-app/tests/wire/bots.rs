use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use attn_app::{Action, Binding, Keymap};
use attn_protocol::{
    AsksUpdatedMessage, Bot, BotsUpdatedMessage, Desktop, DesktopPane, HarnessCatalogMessage,
    InitialStateMessage, ModuleScreen, ModuleSourceEvent, Profile,
    ProfileArrangementChangedMessage, ProfileID, Session, SessionRegisteredMessage,
    SettingsUpdatedMessage,
};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Answer, Daemon, Target, World, key_event, message};
use rune::{Key, KeyEvent, Mods};
use serde_json::{Value, json};

use super::asks::{ask, cache_store};
use super::queue::{one_desktop, turn};
use super::settings::harness_catalogs::{model as catalog_model, options, picker_open};
use super::sidebar::{chord, session};

const PAGE: &str = include_str!("../../../../../internal/modules/builtin/bots/page.luau");
const CHANGE: &str = include_str!("../../../../../internal/modules/builtin/bots/change.luau");
const QUESTION: &str = include_str!("../../../../../internal/modules/builtin/bots/question.luau");
const WORKERS: &str = include_str!("../../../../../internal/modules/builtin/bots/workers.luau");
const EXCHANGE: &str = include_str!("../../../../../internal/modules/builtin/bots/exchange.luau");
const WORKER: &str = include_str!("../../../../../internal/modules/builtin/bots/worker.luau");
const WORKER_LIST: &str =
    include_str!("../../../../../internal/modules/builtin/bots/worker_list.luau");
const WORKER_PAGES: &str =
    include_str!("../../../../../internal/modules/builtin/bots/worker_pages.luau");
const MEMORY: &str = include_str!("../../../../../internal/modules/builtin/bots/memory.luau");
const SKILLS: &str = include_str!("../../../../../internal/modules/builtin/bots/skills.luau");
const DIFF: &str = include_str!("../../../../../internal/modules/builtin/bots/diff.luau");
const ROUTINES: &str = include_str!("../../../../../internal/modules/builtin/bots/routines.luau");
const WHEN: &str = include_str!("../../../../../internal/modules/builtin/bots/when.luau");
const RUN: &str = include_str!("../../../../../internal/modules/builtin/bots/run.luau");

pub(super) fn the_bots_module() -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "bots".into(),
        title: "Bot".into(),
        profile_id: ProfileID::new("work"),
        version: 1,
        files: BTreeMap::from([
            ("page.luau".to_owned(), PAGE.to_owned()),
            ("change.luau".to_owned(), CHANGE.to_owned()),
            ("question.luau".to_owned(), QUESTION.to_owned()),
            ("workers.luau".to_owned(), WORKERS.to_owned()),
            ("exchange.luau".to_owned(), EXCHANGE.to_owned()),
            ("worker.luau".to_owned(), WORKER.to_owned()),
            ("worker_list.luau".to_owned(), WORKER_LIST.to_owned()),
            ("worker_pages.luau".to_owned(), WORKER_PAGES.to_owned()),
            ("memory.luau".to_owned(), MEMORY.to_owned()),
            ("skills.luau".to_owned(), SKILLS.to_owned()),
            ("diff.luau".to_owned(), DIFF.to_owned()),
            ("routines.luau".to_owned(), ROUTINES.to_owned()),
            ("when.luau".to_owned(), WHEN.to_owned()),
            ("run.luau".to_owned(), RUN.to_owned()),
        ]),
        screens: vec![
            ModuleScreen {
                name: "page".into(),
                place: attn_protocol::ModulePlace::Tile,
                title: Some("Bot".into()),
                script: Some("page.luau".into()),
                ..ModuleScreen::default()
            },
            ModuleScreen {
                name: "change".into(),
                place: attn_protocol::ModulePlace::Chat,
                script: Some("change.luau".into()),
                ..ModuleScreen::default()
            },
            ModuleScreen {
                name: "run".into(),
                place: attn_protocol::ModulePlace::Chat,
                script: Some("run.luau".into()),
                ..ModuleScreen::default()
            },
            ModuleScreen {
                name: "question".into(),
                place: attn_protocol::ModulePlace::Chat,
                script: Some("question.luau".into()),
                ..ModuleScreen::default()
            },
            ModuleScreen {
                name: "workers".into(),
                place: attn_protocol::ModulePlace::Chat,
                script: Some("workers.luau".into()),
                ..ModuleScreen::default()
            },
            ModuleScreen {
                name: "exchange".into(),
                place: attn_protocol::ModulePlace::Chat,
                script: Some("exchange.luau".into()),
                ..ModuleScreen::default()
            },
        ],
        ..ModuleSourceEvent::new()
    }
}

pub(super) fn with_bots(mut state: InitialStateMessage, bots_on: bool) -> InitialStateMessage {
    let settings = state.settings.get_or_insert_with(BTreeMap::new);
    settings.insert("modules_enabled".into(), "true".into());
    settings.insert("chat_agents_enabled".into(), "true".into());
    settings.insert("bots_enabled".into(), bots_on.to_string());
    state
}

pub(super) fn bot(id: &str, name: &str, session_id: &str) -> Bot {
    Bot {
        id: id.into(),
        profile_id: ProfileID::new("work"),
        name: name.into(),
        description: None,
        instructions: String::new(),
        instructions_version: 0,
        description_version: 0,
        skills_version: 0,
        memory_version: 0,
        versions: None,
        folder: format!("/notebook/bots/{id}"),
        session_id: attn_protocol::SessionID::new(session_id),
        last_line: None,
        start_error: None,
        last_line_at: None,
        unread: None,
    }
}

pub(super) fn bot_session(id: &str, bot_id: &str, name: &str, state: &str) -> Session {
    Session {
        id: attn_protocol::SessionID::new(id),
        label: name.into(),
        agent: "claude".into(),
        kind: attn_protocol::SessionKind::Chat,
        bot: Some(bot_id.into()),
        directory: format!("/notebook/bots/{bot_id}").into(),
        profile_id: ProfileID::new("work"),
        state: attn_protocol::SessionState::from_wire(state),
        ..Session::default()
    }
}

pub(super) fn routine_chat(id: &str, routine: i64, name: &str, state: &str) -> Session {
    Session {
        bot: None,
        routine: Some(routine),
        hidden: Some(true),
        ..bot_session(id, "ledger", name, state)
    }
}

pub(super) fn bot_desktop(
    session_id: &str,
    name: &str,
    leaves: &[Value],
    revision: i64,
) -> Desktop {
    let mut parts = vec![pane("p-bot")];
    parts.extend(leaves.iter().cloned());
    let active_pane_id = leaves
        .last()
        .and_then(|leaf| leaf["tile_id"].as_str())
        .unwrap_or("p-bot")
        .to_owned();
    Desktop {
        id: "work/desktop_1".into(),
        profile_id: ProfileID::new("work"),
        name: "Work".into(),
        shortcut_slot: Some(1),
        order_key: "1".into(),
        tree_json: if parts.len() == 1 {
            pane("p-bot").to_string()
        } else {
            row(parts).to_string()
        },
        active_pane_id,
        panes: vec![DesktopPane {
            desktop_id: "work/desktop_1".into(),
            pane_id: "p-bot".into(),
            session_id: attn_protocol::SessionID::new(session_id),
            title: name.into(),
            kind: attn_protocol::LayoutPaneKind::Chat,
            ..DesktopPane::default()
        }],
        revision,
        ..Desktop::default()
    }
}

pub(super) fn arrangement(desktop: Desktop) -> Value {
    message(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: desktop.id.clone(),
            ..Profile::default()
        },
        desktops: vec![desktop],
        ..ProfileArrangementChangedMessage::new()
    })
}

pub(super) fn deliver_empty_chat(world: &mut World, session_id: &str) {
    let payload =
        json!([{"_tag": "timeline", "timeline": {"conversation": "c1", "rows": [], "state": {}}}]);
    world
        .daemon
        .deliver(&format!("wire-client/{session_id}"), 1, true, &payload);
    world.settle();
}

fn press_key(world: &mut World, key: Key, mods: Mods) {
    world.gesture(|app| app.key(KeyEvent { key, mods }));
    world.settle();
}

fn submit_mods() -> Mods {
    if super::mac() {
        Mods {
            cmd: true,
            ..Mods::default()
        }
    } else {
        Mods {
            ctrl: true,
            ..Mods::default()
        }
    }
}

fn close_key() -> KeyEvent {
    match Keymap::from_setting(None, attn_testkit::platform()).binding(&Action::SessionClose) {
        Some(Binding::Chord(chord)) => key_event(&chord),
        other => panic!("close has no single chord: {other:?}"),
    }
}

#[test]
fn bots_section_shows_only_while_bots_enabled_is_on() {
    let mut initial = with_bots(
        one_desktop(vec![
            session("a1", "idle"),
            bot_session("s-ledger", "ledger", "Ledger", "idle"),
        ]),
        false,
    );
    initial.bots = Some(vec![bot("ledger", "Ledger", "s-ledger")]);
    let mut world = World::start(Daemon::scripted().state(initial));
    world.open_desktop();
    assert!(
        world
            .screen()
            .find(Target::key("sidebar.bots.section"))
            .is_none(),
        "BOTS section stays hidden while bots_enabled is off"
    );

    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(BTreeMap::from([
            ("modules_enabled".into(), "true".into()),
            ("chat_agents_enabled".into(), "true".into()),
            ("bots_enabled".into(), "true".into()),
        ])),
        ..SettingsUpdatedMessage::new()
    });
    world.settle_until("BOTS section shows once bots_enabled turns on", |world| {
        world
            .screen()
            .find(Target::key("sidebar.bots.section"))
            .is_some()
    });
    assert!(
        world
            .screen()
            .find(Target::key("sidebar.bots.add"))
            .is_some(),
        "the + button shows beside BOTS"
    );
    assert!(
        world
            .screen()
            .find(Target::key("sidebar.bot.ledger"))
            .is_some(),
        "Ledger shows under BOTS"
    );
    assert!(
        world
            .screen()
            .find(Target::key("sidebar.session.s-ledger"))
            .is_none(),
        "a bot's chat is listed under BOTS, not as a regular session row"
    );
}

#[test]
fn bot_sessions_are_queued_and_closable_while_bots_enabled_is_off() {
    let mut s_ledger = bot_session("s-ledger", "ledger", "Ledger", "idle");
    s_ledger.turn_owed = Some(true);
    let waiting = turn("a1", 5);

    let mut desktop = bot_desktop("s-ledger", "Ledger", &[], 1);
    desktop.tree_json = row(vec![pane("p-bot"), pane("p-a1")]).to_string();
    desktop.panes.push(DesktopPane {
        desktop_id: "work/desktop_1".into(),
        pane_id: "p-a1".into(),
        session_id: attn_protocol::SessionID::new("a1"),
        title: "a1".into(),
        ..DesktopPane::default()
    });

    let mut initial = with_bots(
        InitialStateMessage {
            selected_profile_id: Some(ProfileID::new("work")),
            profiles: Some(vec![Profile {
                id: ProfileID::new("work"),
                name: "Work".into(),
                current_desktop_id: "work/desktop_1".into(),
                ..Profile::default()
            }]),
            desktops: Some(vec![desktop]),
            sessions: Some(vec![s_ledger, waiting]),
            bots: Some(vec![bot("ledger", "Ledger", "s-ledger")]),
            ..InitialStateMessage::new()
        },
        false,
    );
    initial
        .settings
        .as_mut()
        .unwrap()
        .insert("queue_mode_enabled".into(), "true".into());

    let mut world = World::start_sized(Daemon::scripted().state(initial), (1400.0, 900.0));
    assert!(
        world
            .screen()
            .find(Target::key("sidebar.bots.section"))
            .is_none(),
        "BOTS section stays hidden while bots_enabled is off"
    );
    assert!(
        world
            .screen()
            .find(Target::key("queue-turn.s-ledger"))
            .is_some(),
        "existing bot session appears in the queue while bots_enabled is off"
    );

    world.gesture(|app| app.click(Target::key("queue.desktop.1")));
    world.settle();

    world.gesture(|app| app.key(close_key()));
    world.settle();
    assert!(
        world
            .daemon
            .sent_of("desktop_close_tile")
            .iter()
            .any(|m| m["tile_id"] == "p-bot"),
        "SessionClose closes the bot pane while bots_enabled is off"
    );

    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(BTreeMap::from([
            ("modules_enabled".into(), "true".into()),
            ("chat_agents_enabled".into(), "true".into()),
            ("bots_enabled".into(), "false".into()),
            ("queue_mode_enabled".into(), "false".into()),
        ])),
        ..SettingsUpdatedMessage::new()
    });
    world.settle_until(
        "existing bot session shows as a regular session row while bots_enabled is off",
        |world| {
            world
                .screen()
                .find(Target::key("sidebar.session.s-ledger"))
                .is_some()
        },
    );

    world.gesture(|app| app.click(Target::role("button").name("Close Work")));
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("close_desktop.confirm"))
            .is_some(),
        "closing a desktop containing an existing bot chat proceeds while bots_enabled is off"
    );
    world.gesture(|app| app.click(Target::key("close_desktop.cancel")));
    world.settle();

    world.gesture(|app| app.click(Target::key("sidebar.session.s-ledger.actions")));
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("session.menu.close"))
            .is_some(),
        "session menu offers Close session while bots_enabled is off"
    );
    world.gesture(|app| app.click(Target::key("session.menu.close")));
    world.settle();
    assert!(
        world
            .daemon
            .sent_of("unregister")
            .iter()
            .any(|m| m["id"] == "s-ledger"),
        "Close session unregisters an existing bot chat while bots_enabled is off"
    );
}

#[test]
fn making_a_bot_from_sidebar_plus_opens_its_empty_chat() {
    let initial = with_bots(one_desktop(vec![session("a1", "idle")]), true);
    let mut world = World::start_sized(Daemon::scripted().state(initial), (1400.0, 900.0));
    world.open_desktop();

    world.daemon.on("bot_new", move |request| {
        let ledger = bot("ledger", "Ledger", "s-ledger");
        let ledger_session = bot_session("s-ledger", "ledger", "Ledger", "idle");
        vec![
            json!({
                "event": "command_outcome",
                "request_id": request["request_id"],
                "outcome": "ok"
            }),
            message(SessionRegisteredMessage {
                session: ledger_session,
                ..SessionRegisteredMessage::new()
            }),
            message(BotsUpdatedMessage {
                profile_id: ProfileID::new("work"),
                bots: vec![ledger],
                ..BotsUpdatedMessage::new()
            }),
        ]
    });
    world.daemon.on("desktop_show_session", |request| {
        if request["session_id"] == "s-ledger" {
            vec![arrangement(bot_desktop("s-ledger", "Ledger", &[], 2))]
        } else {
            vec![]
        }
    });

    world.gesture(|app| app.click(Target::key("sidebar.bots.add")));
    world.settle_until("inline make box opens", |world| {
        world
            .screen()
            .find(Target::key("sidebar.bots.name"))
            .is_some()
    });

    // Type Ledger and submit with Enter.
    world.gesture(|app| app.type_text("Ledger"));
    press_key(&mut world, Key::Enter, Mods::default());
    world.settle_until("Ledger row appears", |world| {
        world
            .screen()
            .find(Target::key("sidebar.bot.ledger"))
            .is_some()
    });
    deliver_empty_chat(&mut world, "s-ledger");
    world.settle_until("empty bot chat renders", |world| {
        world
            .screen()
            .find(Target::key("tile.p-bot.bot.write_instructions"))
            .is_some()
    });
    assert_eq!(world.daemon.sent_of("bot_new").len(), 1);
    assert_eq!(world.daemon.sent_of("bot_new")[0]["name"], "Ledger");
    assert!(
        world
            .daemon
            .sent_of("desktop_show_session")
            .iter()
            .any(|m| m["session_id"] == "s-ledger"),
        "making a bot asks the daemon to show the new bot's chat"
    );
    assert!(
        world
            .screen()
            .find(Target::key("sidebar.bots.name"))
            .is_none(),
        "make box closes once the bot is made"
    );
    assert!(
        world
            .screen()
            .find(Target::key("tile.p-bot.bot.page"))
            .is_some(),
        "bot chat header shows the details button"
    );
    let [x, y, w, h] = world.rect("tile.p-bot.bot.page");
    let button = ((x + w / 2.0) as f32, (y + h / 2.0) as f32);
    world.gesture(|app| app.move_to(button));
    world.advance(std::time::Duration::from_secs(1));
    assert_eq!(
        world.runtime().help_tooltip().map(|(text, _)| text),
        Some("Open Ledger's details")
    );
    let empty_words = super::drawn_words(&world, "tile.p-bot.bot.empty").unwrap_or_default();
    assert!(
        empty_words.contains("Tell Ledger what it is for."),
        "an empty chat of a bot with no instructions asks what it is for, got {empty_words:?}"
    );
}

pub(super) fn change_profile(world: &mut World, profile: &str) {
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new(profile),
            name: profile.into(),
            current_desktop_id: format!("{profile}-d1"),
            revision: 1,
            ..Profile::default()
        },
        desktops: vec![Desktop {
            id: format!("{profile}-d1"),
            profile_id: ProfileID::new(profile),
            order_key: "k1".into(),
            ..Desktop::default()
        }],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
}

#[test]
fn a_change_of_profile_closes_the_bot_name_card_and_leaves_what_it_was_making_to_its_own_profile() {
    let initial = with_bots(one_desktop(vec![session("a1", "idle")]), true);
    let mut world = World::start_sized(Daemon::scripted().state(initial), (1400.0, 900.0));
    world.open_desktop();
    world.daemon.answer_in_turn("bot_new", [Answer::Hold]);
    world.gesture(|app| app.click(Target::key("sidebar.bots.add")));
    world.settle();
    world.gesture(|app| app.type_text("Ledger"));
    press_key(&mut world, Key::Enter, Mods::default());
    let asked = world.daemon.sent_of("bot_new")[0].clone();
    let name_field = |world: &World| world.screen().find(Target::key("sidebar.bots.name"));
    assert!(name_field(&world).is_some());

    change_profile(&mut world, "home");
    assert!(
        name_field(&world).is_none(),
        "the name card stays in the profile it was opened in"
    );

    world.daemon.emit(BotsUpdatedMessage {
        profile_id: ProfileID::new("home"),
        bots: vec![Bot {
            profile_id: ProfileID::new("home"),
            ..bot("home-ledger", "Ledger", "s-home-ledger")
        }],
        ..BotsUpdatedMessage::new()
    });
    world.daemon.reply_to(
        &asked,
        json!({
            "event": "command_outcome",
            "request_id": asked["request_id"],
            "outcome": "ok"
        }),
    );
    world.settle();
    assert!(
        world.daemon.sent_of("desktop_show_session").is_empty(),
        "a bot made in one profile opens nothing in another"
    );
    change_profile(&mut world, "work");
    assert!(name_field(&world).is_none());
}

#[test]
fn bot_rows_say_busy_and_unread_and_block_normal_session_close() {
    let mut b_work = bot("inbox", "Inbox", "s-inbox");
    b_work.last_line = Some("Sorting 12 messages".into());
    let mut b_unread = bot("ledger", "Ledger", "s-ledger");
    b_unread.last_line = Some("March expenses totaled 412 EUR".into());
    b_unread.unread = Some(1);
    let mut b_idle = bot("notes", "Notes", "s-notes");
    b_idle.description = Some("Meeting notes and recaps".into());

    let s_work = bot_session("s-inbox", "inbox", "Inbox", "working");
    let mut s_unread = bot_session("s-ledger", "ledger", "Ledger", "idle");
    s_unread.turn_owed = Some(true);
    let mut s_idle = bot_session("s-notes", "notes", "Notes", "idle");
    s_idle.turn_owed = Some(false);
    let waiting = turn("a1", 5);

    let mut desktop = bot_desktop("s-notes", "Notes", &[], 1);
    desktop.tree_json = row(vec![pane("p-bot"), pane("p-ledger"), pane("p-a1")]).to_string();
    desktop.panes.push(DesktopPane {
        desktop_id: "work/desktop_1".into(),
        pane_id: "p-ledger".into(),
        session_id: attn_protocol::SessionID::new("s-ledger"),
        title: "Ledger".into(),
        kind: attn_protocol::LayoutPaneKind::Chat,
        ..DesktopPane::default()
    });
    desktop.panes.push(DesktopPane {
        desktop_id: "work/desktop_1".into(),
        pane_id: "p-a1".into(),
        session_id: attn_protocol::SessionID::new("a1"),
        title: "a1".into(),
        ..DesktopPane::default()
    });

    let mut initial = with_bots(
        InitialStateMessage {
            selected_profile_id: Some(ProfileID::new("work")),
            profiles: Some(vec![Profile {
                id: ProfileID::new("work"),
                name: "Work".into(),
                current_desktop_id: "work/desktop_1".into(),
                ..Profile::default()
            }]),
            desktops: Some(vec![desktop]),
            sessions: Some(vec![s_work, s_unread, s_idle, waiting]),
            bots: Some(vec![b_work, b_unread, b_idle]),
            ..InitialStateMessage::new()
        },
        true,
    );
    initial
        .settings
        .as_mut()
        .unwrap()
        .insert("queue_mode_enabled".into(), "true".into());

    let mut world = World::start_sized(Daemon::scripted().state(initial), (1400.0, 900.0));
    assert!(
        world.screen().find(Target::key("queue-turn.a1")).is_some(),
        "a regular waiting session appears in the queue waiting well"
    );
    assert!(
        world
            .screen()
            .find(Target::key("queue-turn.s-ledger"))
            .is_none(),
        "bot sessions do not appear in the queue waiting well"
    );

    world.gesture(|app| app.click(Target::key("queue.desktop.1")));
    world.settle();

    let inbox = world
        .screen()
        .find(Target::key("sidebar.bot.inbox"))
        .expect("Inbox row");
    assert_eq!(inbox.value.as_deref(), Some("busy"));
    let ledger = world
        .screen()
        .find(Target::key("sidebar.bot.ledger"))
        .expect("Ledger row");
    assert_eq!(ledger.value.as_deref(), Some("1 unread message"));
    let notes = world
        .screen()
        .find(Target::key("sidebar.bot.notes"))
        .expect("Notes row");
    assert_eq!(notes.value.as_deref(), Some("selected, idle"));

    // Trying to close the active bot chat via SessionClose is refused naming attn bot remove.
    world.gesture(|app| app.key(close_key()));
    world.settle();
    assert!(
        world.daemon.sent_of("unregister").is_empty(),
        "SessionClose never unregisters a bot chat"
    );
    let notice = world
        .screen()
        .find(Target::key("notice.text"))
        .and_then(|n| n.name)
        .unwrap_or_default();
    assert!(
        notice.contains("attn bot remove notes"),
        "refusal names attn bot remove <id>, got {notice:?}"
    );
}

#[test]
fn bot_page_saves_multiline_instructions_with_keys_only_and_keeps_text_on_refusal() {
    let ledger = bot("ledger", "Ledger", "s-ledger");
    let ledger_session = bot_session("s-ledger", "ledger", "Ledger", "idle");
    let initial = with_bots(
        InitialStateMessage {
            selected_profile_id: Some(ProfileID::new("work")),
            profiles: Some(vec![Profile {
                id: ProfileID::new("work"),
                name: "Work".into(),
                current_desktop_id: "work/desktop_1".into(),
                ..Profile::default()
            }]),
            desktops: Some(vec![bot_desktop("s-ledger", "Ledger", &[], 1)]),
            sessions: Some(vec![ledger_session]),
            bots: Some(vec![ledger.clone()]),
            ..InitialStateMessage::new()
        },
        true,
    );

    let mut world = World::start_sized(Daemon::scripted().state(initial), (1600.0, 900.0));
    world.daemon.emit(the_bots_module());
    world.open_desktop();
    deliver_empty_chat(&mut world, "s-ledger");

    let tiles: Arc<Mutex<Vec<Value>>> = Arc::default();
    let docked = tiles.clone();
    world.daemon.on("desktop_dock_tile", move |request| {
        let mut tiles = docked.lock().unwrap();
        tiles.push(json!({
            "type": "tile",
            "tile_id": request["tile_id"],
            "tile_kind": request["tile_kind"],
            "tile_params": request["tile_params"],
        }));
        arrangement(bot_desktop(
            "s-ledger",
            "Ledger",
            &tiles,
            tiles.len() as i64 + 1,
        ))
    });

    let refuse_next = Arc::new(Mutex::new(false));
    let refuse_flag = refuse_next.clone();
    let saved_bot = Arc::new(Mutex::new(ledger));
    let saved_bot_ref = saved_bot.clone();
    world.daemon.on("bot_set", move |request| {
        if *refuse_flag.lock().unwrap() {
            return vec![json!({
                "event": "command_outcome",
                "request_id": request["request_id"],
                "outcome": "refused",
                "reason": "disk full"
            })];
        }
        let mut b = saved_bot_ref.lock().unwrap();
        if let Some(instr) = request["instructions"].as_str() {
            b.instructions = instr.to_owned();
            b.instructions_version += 1;
        }
        vec![
            json!({
                "event": "command_outcome",
                "request_id": request["request_id"],
                "outcome": "ok"
            }),
            message(BotsUpdatedMessage {
                profile_id: ProfileID::new("work"),
                bots: vec![b.clone()],
                ..BotsUpdatedMessage::new()
            }),
        ]
    });

    // Open the page via Write instructions -> opens beside the bot's chat on Instructions with focus.
    world.gesture(|app| app.click(Target::key("tile.p-bot.bot.write_instructions")));
    world.settle_until("bot page opens on Instructions", |world| {
        world
            .screen()
            .find(Target::role("multiline-text-input").name("Instructions"))
            .is_some()
    });
    let dock = &world.daemon.sent_of("desktop_dock_tile")[0];
    assert_eq!(dock["anchor_id"], "p-bot");
    assert_eq!(dock["edge"], "right");
    assert!(
        world
            .screen()
            .find(Target::key("tile.p-bot.bot.page"))
            .is_some(),
        "bot chat stays visible beside its page"
    );

    // Keys only: type two lines separated by Enter, then submit with Cmd/Ctrl+Enter.
    world.gesture(|app| app.type_text("Answer in one sentence."));
    press_key(&mut world, Key::Enter, Mods::default());
    world.gesture(|app| app.type_text("Start with OK:"));
    press_key(&mut world, Key::Enter, submit_mods());

    world.settle_until("bot_set succeeds and shows Saved", |world| {
        world.daemon.sent_of("bot_set").len() == 1
            && world
                .screen()
                .all(Target::role("label"))
                .iter()
                .any(|n| n.name.as_deref() == Some("✓ Saved"))
    });
    assert_eq!(
        world.daemon.sent_of("bot_set")[0]["instructions"],
        "Answer in one sentence.\nStart with OK:"
    );

    // Pressing the button again reuses the same tile rather than docking a second one.
    world.gesture(|app| app.click(Target::key("tile.p-bot.bot.page")));
    world.settle();
    assert_eq!(
        world.daemon.sent_of("desktop_dock_tile").len(),
        1,
        "the details button reuses the existing bot page tile"
    );

    // Refused save leaves the text in the field and shows the home's reason.
    *refuse_next.lock().unwrap() = true;
    world.gesture(|app| {
        app.click(Target::role("multiline-text-input").name("Instructions"));
    });
    world.settle();
    press_key(&mut world, Key::Enter, Mods::default());
    world.gesture(|app| app.type_text("Keep this line."));
    press_key(&mut world, Key::Enter, submit_mods());

    world.settle_until("refusal reason shows on page", |world| {
        world
            .screen()
            .all(Target::role("label"))
            .iter()
            .any(|n| n.name.as_deref() == Some("disk full"))
    });
    let field = world
        .screen()
        .find(Target::role("multiline-text-input").name("Instructions"))
        .expect("instructions field still present");
    assert!(
        field
            .value
            .as_deref()
            .unwrap_or_default()
            .contains("Keep this line."),
        "refused save keeps the edited text in the field: {:?}",
        field.value
    );
}

#[test]
fn bot_page_profile_tab_shows_chat_model_and_confirms_removal() {
    let mut ledger = bot("ledger", "Ledger", "s-ledger");
    ledger.description = Some("Tracks expenses".into());
    ledger.instructions = "Keep totals concise.".into();
    ledger.instructions_version = 1;
    let ledger_session = bot_session("s-ledger", "ledger", "Ledger", "idle");
    let initial = with_bots(
        InitialStateMessage {
            selected_profile_id: Some(ProfileID::new("work")),
            profiles: Some(vec![Profile {
                id: ProfileID::new("work"),
                name: "Work".into(),
                current_desktop_id: "work/desktop_1".into(),
                ..Profile::default()
            }]),
            desktops: Some(vec![bot_desktop("s-ledger", "Ledger", &[], 1)]),
            sessions: Some(vec![ledger_session]),
            bots: Some(vec![ledger]),
            ..InitialStateMessage::new()
        },
        true,
    );

    let daemon = Daemon::scripted().state(initial);
    daemon.on("harness_models", |request| {
        let models = match request["harness"].as_str() {
            Some("claude") => vec![catalog_model(
                "claude",
                "claude-sonnet-4-6",
                "Sonnet 4.6",
                None,
                &["medium", "high"],
            )],
            _ => vec![],
        };
        message(attn_protocol::HarnessModelsResultMessage {
            success: true,
            models,
            ..attn_protocol::HarnessModelsResultMessage::new()
        })
    });
    daemon.on("chat_providers", |request| {
        let agent = request["agent"].as_str().unwrap_or_default().to_owned();
        message(attn_protocol::ChatProvidersResultMessage {
            host: String::new(),
            agent: agent.clone(),
            provider: Some(attn_protocol::ChatProvider {
                id: agent.clone(),
                name: agent.clone(),
                kind: agent,
                status: attn_protocol::ChatProviderStatus::Ready,
                ..attn_protocol::ChatProvider::default()
            }),
            success: true,
            ..attn_protocol::ChatProvidersResultMessage::new()
        })
    });
    let mut world = World::start_sized(daemon, (1600.0, 900.0));
    world.daemon.emit(HarnessCatalogMessage {
        harnesses: attn_testkit::built_in_harnesses(),
        ..HarnessCatalogMessage::new()
    });
    world.daemon.emit(the_bots_module());
    world.open_desktop();
    world.daemon.deliver(
        "wire-client/s-ledger",
        1,
        true,
        &json!([{
            "_tag": "timeline",
            "timeline": {
                "conversation": "c1",
                "rows": [],
                "state": {
                    "status": "idle",
                    "model": {"harness": "claude", "model": "claude-sonnet-4-6"}
                }
            }
        }]),
    );
    world.settle();

    let tiles: Arc<Mutex<Vec<Value>>> = Arc::default();
    let docked = tiles.clone();
    world.daemon.on("desktop_dock_tile", move |request| {
        let mut tiles = docked.lock().unwrap();
        tiles.push(json!({
            "type": "tile",
            "tile_id": request["tile_id"],
            "tile_kind": request["tile_kind"],
            "tile_params": request["tile_params"],
        }));
        arrangement(bot_desktop(
            "s-ledger",
            "Ledger",
            &tiles,
            tiles.len() as i64 + 1,
        ))
    });
    world.daemon.on("bot_remove", |request| {
        vec![
            json!({
                "event": "command_outcome",
                "request_id": request["request_id"],
                "outcome": "ok"
            }),
            message(BotsUpdatedMessage {
                profile_id: ProfileID::new("work"),
                bots: vec![],
                ..BotsUpdatedMessage::new()
            }),
        ]
    });

    // Bot with instructions opens beside its chat on the Profile tab, under the bot's own name.
    world.gesture(|app| app.click(Target::role("button").name("Open Ledger's details")));
    world.settle_until("bot page opens on Profile", |world| {
        world
            .screen()
            .find(Target::role("button").name("Remove bot"))
            .is_some()
    });
    let dock = &world.daemon.sent_of("desktop_dock_tile")[0];
    assert_eq!(dock["anchor_id"], "p-bot");
    assert_eq!(dock["edge"], "right");
    assert!(
        world
            .screen()
            .find(Target::key("tile.p-bot.bot.page"))
            .is_some(),
        "bot chat stays visible beside the Profile tab"
    );
    let tile = format!("tile.{}", dock["tile_id"].as_str().unwrap());
    let words = super::drawn_words(&world, &tile).unwrap_or_default();
    assert!(words.starts_with("Ledger"), "the tile is titled {words:?}");
    assert!(
        world
            .screen()
            .all(Target::role("label"))
            .iter()
            .any(|n| n.name.as_deref() == Some("/notebook/bots/ledger")),
        "Profile shows the bot's folder"
    );

    let model_button = world
        .screen()
        .all(Target::role("button"))
        .into_iter()
        .find(|n| {
            n.name
                .as_deref()
                .is_some_and(|label| label.contains("Sonnet 4.6"))
        })
        .expect("Profile shows the chat's current model button");
    world.gesture(|app| app.click(Target::role("button").name(model_button.name.unwrap())));
    world.settle_until("chat.model opens the model picker", picker_open);
    let listed: Vec<String> = options(&world, "models")
        .into_iter()
        .map(|(name, ..)| name)
        .collect();
    assert!(
        listed.iter().any(|name| name == "Sonnet 4.6"),
        "model picker lists the bot chat's model, got {listed:?}"
    );
    press_key(&mut world, Key::Escape, Mods::default());

    // Clicking Remove bot opens confirmation naming what goes and what stays.
    world.gesture(|app| app.click(Target::role("button").name("Remove bot")));
    world.settle_until("remove confirmation opens", |world| {
        world
            .screen()
            .find(Target::key("remove_bot.confirm"))
            .is_some()
    });
    let dialog_words = world
        .screen()
        .descendants(Target::role("dialog").name("Remove Ledger?"))
        .into_iter()
        .filter_map(|n| n.name)
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        dialog_words.contains("chat") && dialog_words.contains("/notebook/bots/ledger"),
        "confirmation names what goes and what stays: {dialog_words:?}"
    );

    world.gesture(|app| app.click(Target::key("remove_bot.confirm")));
    world.settle_until("bot_remove sends and bot leaves sidebar", |world| {
        world.daemon.sent_of("bot_remove").len() == 1
            && world
                .screen()
                .find(Target::key("sidebar.bot.ledger"))
                .is_none()
    });
    assert_eq!(world.daemon.sent_of("bot_remove")[0]["bot"], "ledger");
}

#[test]
fn bot_page_and_sidebar_agree_on_non_ascii_mark_initial_and_color() {
    let mut orjan = bot("orjan", "Örjan", "s-orjan");
    orjan.instructions = "Answer concisely.".into();
    orjan.instructions_version = 1;
    let orjan_session = bot_session("s-orjan", "orjan", "Örjan", "idle");
    let initial = with_bots(
        InitialStateMessage {
            selected_profile_id: Some(ProfileID::new("work")),
            profiles: Some(vec![Profile {
                id: ProfileID::new("work"),
                name: "Work".into(),
                current_desktop_id: "work/desktop_1".into(),
                ..Profile::default()
            }]),
            desktops: Some(vec![bot_desktop("s-orjan", "Örjan", &[], 1)]),
            sessions: Some(vec![orjan_session]),
            bots: Some(vec![orjan]),
            ..InitialStateMessage::new()
        },
        true,
    );

    let mut world = World::start_sized(Daemon::scripted().state(initial), (1600.0, 900.0));
    world.daemon.emit(the_bots_module());
    world.open_desktop();

    let tiles: Arc<Mutex<Vec<Value>>> = Arc::default();
    let docked = tiles.clone();
    world.daemon.on("desktop_dock_tile", move |request| {
        let mut tiles = docked.lock().unwrap();
        tiles.push(json!({
            "type": "tile",
            "tile_id": request["tile_id"],
            "tile_kind": request["tile_kind"],
            "tile_params": request["tile_params"],
        }));
        arrangement(bot_desktop(
            "s-orjan",
            "Örjan",
            &tiles,
            tiles.len() as i64 + 1,
        ))
    });

    world.gesture(|app| app.click(Target::key("tile.p-bot.bot.page")));
    world.settle_until("bot page opens on Profile for Örjan", |world| {
        world
            .screen()
            .find(Target::role("button").name("Remove bot"))
            .is_some()
    });

    let all = world.runtime().elements();
    let page_mark = all
        .iter()
        .find(|e| {
            e.key
                .as_deref()
                .is_some_and(|k| k.ends_with(":profile.mark"))
        })
        .expect("page mark element");
    assert!(
        all.iter().any(|e| {
            e.text.as_deref() == Some("Ö")
                && e.parent.is_some_and(|p| all[p].path == page_mark.path)
        }),
        "page mark shows the full first UTF-8 character for Örjan"
    );
    let sidebar_row = all
        .iter()
        .find(|e| e.key.as_deref() == Some("sidebar.bot.orjan"))
        .expect("sidebar bot row");
    let sidebar_initial = all
        .iter()
        .find(|e| {
            e.text.as_deref() == Some("Ö")
                && std::iter::successors(Some(*e), |n| n.parent.map(|p| &all[p]))
                    .any(|a| a.path == sidebar_row.path)
        })
        .expect("sidebar mark initial Ö");
    let sidebar_mark = &all[sidebar_initial.parent.expect("sidebar mark container")];
    assert_ne!(
        page_mark.fill,
        rune::Color::TRANSPARENT,
        "page mark has a fill color"
    );
    assert_eq!(
        page_mark.fill, sidebar_mark.fill,
        "page mark and sidebar mark use the same color for Örjan"
    );
}

#[test]
fn bot_page_keeps_unsaved_edits_in_all_three_fields_across_script_restart() {
    let mut ledger = bot("ledger", "Ledger", "s-ledger");
    ledger.description = Some("Tracks expenses".into());
    ledger.instructions = "Keep totals concise.".into();
    ledger.instructions_version = 1;
    let ledger_session = bot_session("s-ledger", "ledger", "Ledger", "idle");
    let initial = with_bots(
        InitialStateMessage {
            selected_profile_id: Some(ProfileID::new("work")),
            profiles: Some(vec![Profile {
                id: ProfileID::new("work"),
                name: "Work".into(),
                current_desktop_id: "work/desktop_1".into(),
                ..Profile::default()
            }]),
            desktops: Some(vec![bot_desktop("s-ledger", "Ledger", &[], 1)]),
            sessions: Some(vec![ledger_session]),
            bots: Some(vec![ledger]),
            ..InitialStateMessage::new()
        },
        true,
    );

    let mut world = World::start_sized(Daemon::scripted().state(initial), (1600.0, 900.0));
    world.daemon.emit(the_bots_module());
    world.open_desktop();

    let tiles: Arc<Mutex<Vec<Value>>> = Arc::default();
    let docked = tiles.clone();
    world.daemon.on("desktop_dock_tile", move |request| {
        let mut tiles = docked.lock().unwrap();
        tiles.push(json!({
            "type": "tile",
            "tile_id": request["tile_id"],
            "tile_kind": request["tile_kind"],
            "tile_params": request["tile_params"],
        }));
        arrangement(bot_desktop(
            "s-ledger",
            "Ledger",
            &tiles,
            tiles.len() as i64 + 1,
        ))
    });

    world.gesture(|app| app.click(Target::key("tile.p-bot.bot.page")));
    world.settle_until("Profile fields populate from the bot", |world| {
        world
            .screen()
            .find(Target::role("text-input").name("Name"))
            .and_then(|n| n.value)
            .as_deref()
            == Some("Ledger")
    });

    world.gesture(|app| app.click(Target::role("text-input").name("Name")));
    world.gesture(|app| app.type_text(" Draft"));
    world.gesture(|app| app.click(Target::role("text-input").name("Description")));
    world.gesture(|app| app.type_text(" unsaved"));
    world.settle();
    let name_before = world
        .screen()
        .find(Target::role("text-input").name("Name"))
        .and_then(|n| n.value)
        .unwrap_or_default();
    let desc_before = world
        .screen()
        .find(Target::role("text-input").name("Description"))
        .and_then(|n| n.value)
        .unwrap_or_default();
    assert!(
        name_before.contains("Draft"),
        "Name took unsaved text before restart, got {name_before:?}"
    );
    let focused = world.screen().focused().map(|n| (n.role, n.name, n.key));
    assert!(
        desc_before.contains("unsaved"),
        "Description took unsaved text before restart, got desc={desc_before:?}, name={name_before:?}, focused={focused:?}"
    );
    world.gesture(|app| app.click(Target::role("tab").name("Instructions")));
    world.settle_until("Instructions field shows", |world| {
        world
            .screen()
            .find(Target::role("multiline-text-input").name("Instructions"))
            .is_some()
    });
    world.gesture(|app| app.click(Target::role("multiline-text-input").name("Instructions")));
    world.gesture(|app| app.type_text(" Unsaved note."));
    world.settle();

    let mut next_version = the_bots_module();
    next_version.version = 2;
    let next_page = next_version
        .files
        .get("page.luau")
        .expect("page.luau in module")
        .replacen(
            "key = \"save-instructions\",\n\t\t\tlabel = \"Save\",",
            "key = \"save-instructions\",\n\t\t\tlabel = \"Save v2\",",
            1,
        );
    assert!(
        next_page.contains("Save v2"),
        "page.luau source mutated so script actually restarts"
    );
    next_version.files.insert("page.luau".into(), next_page);
    world.daemon.emit(next_version);
    world.settle_until("restarted page script renders", |world| {
        world
            .screen()
            .find(Target::role("button").name("Save v2"))
            .is_some()
    });

    let instr = world
        .screen()
        .find(Target::role("multiline-text-input").name("Instructions"))
        .and_then(|n| n.value)
        .unwrap_or_default();
    assert!(
        instr.contains("Unsaved note."),
        "Instructions keeps unsaved text across script restart, got {instr:?}"
    );

    world.gesture(|app| app.click(Target::role("tab").name("Profile")));
    world.settle_until("Profile tab renders after restart", |world| {
        world
            .screen()
            .find(Target::role("text-input").name("Name"))
            .is_some()
    });
    let name_val = world
        .screen()
        .find(Target::role("text-input").name("Name"))
        .and_then(|n| n.value)
        .unwrap_or_default();
    let desc_val = world
        .screen()
        .find(Target::role("text-input").name("Description"))
        .and_then(|n| n.value)
        .unwrap_or_default();
    assert!(
        name_val.contains("Draft"),
        "Name keeps unsaved text across script restart, got {name_val:?}"
    );
    assert!(
        desc_val.contains("unsaved"),
        "Description keeps unsaved text across script restart, got {desc_val:?}"
    );
}

#[test]
fn chat_model_from_off_desktop_tiles_opens_visible_picker_and_returns_focus() {
    let mut ledger = bot("ledger", "Ledger", "s-ledger");
    ledger.instructions = "Keep totals concise.".into();
    ledger.instructions_version = 1;
    let ledger_session = bot_session("s-ledger", "ledger", "Ledger", "idle");

    let page_tile = json!({
        "type": "tile",
        "tile_id": "t-page",
        "tile_kind": "module",
        "tile_params": json!({
            "module": "bots",
            "screen": "page",
            "subject": {"bot": "ledger"}
        }).to_string(),
    });
    let unanchored_tile = json!({
        "type": "tile",
        "tile_id": "t-plain",
        "tile_kind": "module",
        "tile_params": json!({
            "module": "bots",
            "screen": "plain",
        }).to_string(),
    });
    let desktop_1 = bot_desktop("s-ledger", "Ledger", &[], 1);
    let desktop_2 = Desktop {
        id: "work/desktop_2".into(),
        profile_id: ProfileID::new("work"),
        name: "Page".into(),
        shortcut_slot: Some(2),
        order_key: "2".into(),
        tree_json: row(vec![page_tile, unanchored_tile]).to_string(),
        active_pane_id: "t-page".into(),
        panes: vec![],
        revision: 1,
        ..Desktop::default()
    };

    let initial = with_bots(
        InitialStateMessage {
            selected_profile_id: Some(ProfileID::new("work")),
            profiles: Some(vec![Profile {
                id: ProfileID::new("work"),
                name: "Work".into(),
                current_desktop_id: "work/desktop_1".into(),
                ..Profile::default()
            }]),
            desktops: Some(vec![desktop_1.clone(), desktop_2.clone()]),
            sessions: Some(vec![ledger_session]),
            bots: Some(vec![ledger]),
            ..InitialStateMessage::new()
        },
        true,
    );

    let daemon = Daemon::scripted().state(initial);
    daemon.on("harness_models", |request| {
        let models = match request["harness"].as_str() {
            Some("claude") => vec![catalog_model(
                "claude",
                "claude-sonnet-4-6",
                "Sonnet 4.6",
                None,
                &["medium", "high"],
            )],
            _ => vec![],
        };
        message(attn_protocol::HarnessModelsResultMessage {
            success: true,
            models,
            ..attn_protocol::HarnessModelsResultMessage::new()
        })
    });
    daemon.on("chat_providers", |request| {
        let agent = request["agent"].as_str().unwrap_or_default().to_owned();
        message(attn_protocol::ChatProvidersResultMessage {
            host: String::new(),
            agent: agent.clone(),
            provider: Some(attn_protocol::ChatProvider {
                id: agent.clone(),
                name: agent.clone(),
                kind: agent,
                status: attn_protocol::ChatProviderStatus::Ready,
                ..attn_protocol::ChatProvider::default()
            }),
            success: true,
            ..attn_protocol::ChatProvidersResultMessage::new()
        })
    });

    let mut world = World::start_sized(daemon, (1600.0, 900.0));
    world.daemon.emit(HarnessCatalogMessage {
        harnesses: attn_testkit::built_in_harnesses(),
        ..HarnessCatalogMessage::new()
    });
    let mut module = the_bots_module();
    module.files.insert(
        "plain.luau".into(),
        r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
return {
	render = function()
		return ui.button({
			key = "plain-model",
			label = "Pick model without anchor",
			onPress = function()
				attn.run("chat.model", { id = "s-ledger" })
			end,
		})
	end,
}
"#
        .into(),
    );
    module.screens.push(ModuleScreen {
        name: "plain".into(),
        place: attn_protocol::ModulePlace::Tile,
        title: Some("Plain".into()),
        script: Some("plain.luau".into()),
        ..ModuleScreen::default()
    });
    world.daemon.emit(module);
    world.open_desktop();
    world.daemon.deliver(
        "wire-client/s-ledger",
        1,
        true,
        &json!([{
            "_tag": "timeline",
            "timeline": {
                "conversation": "c1",
                "rows": [],
                "state": {
                    "status": "idle",
                    "model": {"harness": "claude", "model": "claude-sonnet-4-6"}
                }
            }
        }]),
    );
    world.settle();

    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: "work/desktop_2".into(),
            ..Profile::default()
        },
        desktops: vec![desktop_1, desktop_2],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle_until("bot page renders on Desktop 2 without its chat", |world| {
        world
            .screen()
            .find(Target::role("button").name("Chat model: Claude Code · Sonnet 4.6"))
            .is_some()
            && world
                .screen()
                .find(Target::role("button").name("Pick model without anchor"))
                .is_some()
    });

    world.gesture(|app| {
        app.click(Target::role("button").name("Chat model: Claude Code · Sonnet 4.6"))
    });
    world.settle_until("chat.model opens from off-desktop bot page", picker_open);
    let bounds = world
        .screen()
        .bounds(Target::key("settings.route-picker"))
        .expect("route picker is on screen");
    assert!(
        bounds[2] > 0.0 && bounds[3] > 0.0,
        "route picker anchored to bot page has visible bounds, got {bounds:?}"
    );
    let listed: Vec<String> = options(&world, "models")
        .into_iter()
        .map(|(name, ..)| name)
        .collect();
    assert!(
        listed.iter().any(|name| name == "Sonnet 4.6"),
        "off-desktop model picker lists Sonnet 4.6, got {listed:?}"
    );
    press_key(&mut world, Key::Escape, Mods::default());
    assert!(!picker_open(&world), "Escape closes the model picker");
    let returned = world
        .screen()
        .focused()
        .and_then(|n| n.key)
        .unwrap_or_default();
    assert!(
        returned.starts_with("tile.t-page:"),
        "closing the model picker returns focus to the bot page, got {returned:?}"
    );

    world.gesture(|app| app.click(Target::role("button").name("Pick model without anchor")));
    world.settle_until(
        "unanchored chat.model opens from off-desktop screen",
        picker_open,
    );
    let bounds = world
        .screen()
        .bounds(Target::key("settings.route-picker"))
        .expect("unanchored route picker is on screen");
    assert!(
        bounds[2] > 0.0 && bounds[3] > 0.0,
        "unanchored route picker falls back to visible window bounds, got {bounds:?}"
    );
    press_key(&mut world, Key::Escape, Mods::default());
    assert!(
        !picker_open(&world),
        "Escape closes the unanchored model picker"
    );
}

#[test]
fn a_routine_chat_and_a_bots_worker_are_in_no_list_and_the_bots_row_opens_the_bot_chat() {
    let mut asks = routine_chat("s-rent", 7, "Rent check", "waiting_input");
    asks.turn_owed = Some(true);
    let hidden = routine_chat("s-deposit", 8, "Deposit check", "idle");
    let worker = |id: &str, name: &str, hidden: bool| Session {
        worker_of: Some("ledger".into()),
        label: name.into(),
        hidden: hidden.then_some(true),
        ..session(id, "waiting_input")
    };
    let mut desktop = bot_desktop("s-ledger", "Ledger", &[], 1);
    desktop.tree_json = row(vec![
        pane("p-bot"),
        pane("p-rent"),
        pane("p-orders"),
        pane("p-a1"),
    ])
    .to_string();
    for (pane_id, session_id) in [
        ("p-rent", "s-rent"),
        ("p-orders", "s-orders"),
        ("p-a1", "a1"),
    ] {
        desktop.panes.push(DesktopPane {
            desktop_id: "work/desktop_1".into(),
            pane_id: pane_id.into(),
            session_id: attn_protocol::SessionID::new(session_id),
            kind: attn_protocol::LayoutPaneKind::Chat,
            ..DesktopPane::default()
        });
    }
    let mut initial = with_bots(
        InitialStateMessage {
            selected_profile_id: Some(ProfileID::new("work")),
            profiles: Some(vec![Profile {
                id: ProfileID::new("work"),
                name: "Work".into(),
                current_desktop_id: "work/desktop_1".into(),
                ..Profile::default()
            }]),
            desktops: Some(vec![desktop]),
            sessions: Some(vec![
                bot_session("s-ledger", "ledger", "Ledger", "idle"),
                asks,
                hidden,
                worker("s-orders", "Orders table", false),
                worker("s-stock", "Stock table", true),
                turn("a1", 5),
            ]),
            bots: Some(vec![bot("ledger", "Ledger", "s-ledger")]),
            ..InitialStateMessage::new()
        },
        true,
    );
    let settings = initial.settings.as_mut().unwrap();
    settings.insert("queue_mode_enabled".into(), "true".into());
    settings.insert("queue_show_hidden_sessions".into(), "true".into());

    let mut world = World::start_sized(Daemon::scripted().state(initial), (1400.0, 900.0));
    let requires_neither = |world: &World, list: &str| {
        let nodes = world.screen().descendants(Target::key("sidebar"));
        assert!(
            nodes
                .iter()
                .any(|n| n.name.as_deref().unwrap_or_default().contains("a1")),
            "{list} shows the agent beside them"
        );
        for node in nodes {
            for name in ["Rent check", "Deposit check", "Orders table", "Stock table"] {
                assert!(
                    !node.name.as_deref().unwrap_or_default().contains(name),
                    "{list} shows {name}: {node:?}"
                );
            }
        }
    };
    assert!(world.screen().find(Target::key("queue-turn.a1")).is_some());
    requires_neither(&world, "the queue");
    world.gesture(|app| app.click(Target::key("queue.desktop.1")));
    world.settle();
    requires_neither(&world, "the queue's desktops list");

    world.gesture(|app| app.click(Target::key("sidebar.bot.ledger")));
    world.settle();
    assert_eq!(
        world
            .daemon
            .sent_of("desktop_show_session")
            .last()
            .map(|m| m["session_id"].clone()),
        Some(json!("s-ledger")),
        "the bot's row opens the bot chat"
    );

    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(BTreeMap::from([
            ("modules_enabled".into(), "true".into()),
            ("chat_agents_enabled".into(), "true".into()),
            ("bots_enabled".into(), "true".into()),
            ("queue_mode_enabled".into(), "false".into()),
        ])),
        ..SettingsUpdatedMessage::new()
    });
    world.settle_until("the desktops list shows its agents", |world| {
        world
            .screen()
            .find(Target::key("sidebar.session.a1"))
            .is_some()
    });
    requires_neither(&world, "the desktops list");

    world.gesture(|app| app.key(chord(Action::SessionJumpToWaiting)));
    world.settle();
    let shown = world.daemon.sent_of("desktop_show_session");
    assert_eq!(
        shown.last().map(|m| m["session_id"].clone()),
        Some(json!("a1")),
        "the next waiting agent passes over the routine chat that waited longer: {shown:?}"
    );
}

#[test]
fn the_header_of_a_bots_chat_waits_while_a_question_that_the_bot_passed_on_is_open() {
    let worker = Session {
        worker_of: Some("ledger".into()),
        hidden: Some(true),
        ..session("s-worker", "waiting_input")
    };
    let initial = with_bots(
        InitialStateMessage {
            selected_profile_id: Some(ProfileID::new("work")),
            profiles: Some(vec![Profile {
                id: ProfileID::new("work"),
                name: "Work".into(),
                current_desktop_id: "work/desktop_1".into(),
                ..Profile::default()
            }]),
            desktops: Some(vec![bot_desktop("s-ledger", "Ledger", &[], 1)]),
            sessions: Some(vec![
                bot_session("s-ledger", "ledger", "Ledger", "idle"),
                worker,
            ]),
            bots: Some(vec![bot("ledger", "Ledger", "s-ledger")]),
            ..InitialStateMessage::new()
        },
        true,
    );
    let mut world = World::start(Daemon::scripted().state(initial));
    world.open_desktop();
    let header = |world: &mut World, asks| {
        world.daemon.emit(AsksUpdatedMessage {
            profile_id: ProfileID::new("work"),
            asks,
            ..AsksUpdatedMessage::new()
        });
        world.settle();
        let dot = world.screen().find(Target::key("tile.p-bot.state"));
        dot.and_then(|dot| dot.value)
    };
    assert_eq!(header(&mut world, vec![]).as_deref(), Some("idle"));
    let passed = ask("a-1", "s-worker", "Which one?", 1, cache_store().parts);
    assert_eq!(
        header(&mut world, vec![passed]).as_deref(),
        Some("waiting_input")
    );
    assert_eq!(header(&mut world, vec![]).as_deref(), Some("idle"));
}

#[test]
fn three_dots_stand_below_a_bots_last_words_until_it_is_done_with_the_persons_message() {
    let initial = with_bots(
        InitialStateMessage {
            selected_profile_id: Some(ProfileID::new("work")),
            profiles: Some(vec![Profile {
                id: ProfileID::new("work"),
                name: "Work".into(),
                current_desktop_id: "work/desktop_1".into(),
                ..Profile::default()
            }]),
            desktops: Some(vec![bot_desktop("s-iris", "Iris", &[], 1)]),
            sessions: Some(vec![bot_session("s-iris", "iris", "Iris", "working")]),
            bots: Some(vec![bot("iris", "Iris", "s-iris")]),
            ..InitialStateMessage::new()
        },
        true,
    );
    let mut world = World::start(Daemon::scripted().state(initial));
    world.open_desktop();
    world.reduce_motion();
    let rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "Who gets the letter?"},
        {"_tag": "assistant", "id": "a1", "entry": 2, "text": "Mr Berg does."},
        {"_tag": "user", "id": "u2", "entry": 4, "text": "And the invoice?"},
        {"_tag": "assistant", "id": "a2", "entry": 5, "text": "I'll look in your notes."},
        {"_tag": "call", "id": "c1", "entry": 6, "kind": "execute", "name": "Bash",
         "subject": "ls", "status": "running", "approval": {"state": "waiting"}},
    ]);
    let rows = rows.as_array().expect("rows");
    let mut seq = 0;
    let mut shows = |rows: &[Value], state: Value| {
        seq += 1;
        world.daemon.deliver(
            "wire-client/s-iris",
            seq,
            true,
            &json!([{"_tag": "timeline", "timeline": {"conversation": "c1", "rows": rows, "state": state}}]),
        );
        world.settle();
        let side = 8.0 * world.runtime().env.scale;
        let [_, top, _, high] = (world.screen())
            .bounds(Target::key("tile.p-bot.chat"))
            .expect("the chat stands somewhere")
            .map(|pt| pt * world.runtime().env.scale);
        let dots = (attn_testkit::drawn(world.runtime()).iter())
            .filter(|drawn| drawn.rect[2..] == [side, side] && drawn.radii[0] > 0.0)
            .filter(|drawn| (top..top + high).contains(&drawn.rect[1]))
            .count();
        let screen = world.screen().to_string();
        let line = [
            "Working for",
            "Needs your OK",
            "Compacting for",
            "Running in the background",
        ]
        .into_iter()
        .find(|words| screen.contains(words));
        (dots, line)
    };
    let since = attn_testkit::WALL_START_MS;
    let run = |status: &str, began: i64| {
        json!({"status": status, "since": since,
               "stopTarget": {"conversation": "c1", "entry": began}})
    };
    let with = |mut state: Value, field: &str, value: Value| {
        state[field] = value;
        state
    };
    let queued = |item: Value| with(run("working", 6), "inbox", json!([item]));
    let task = json!([{"id": "b1", "kind": "command", "description": "Run the tests"}]);

    assert_eq!(shows(&rows[..2], json!({"status": "idle"})), (0, None));
    assert_eq!(shows(&rows[..3], run("working", 4)), (3, None));
    assert_eq!(shows(&rows[..4], run("working", 4)), (3, None));
    assert_eq!(
        shows(rows, run("working", 4)),
        (0, Some("Needs your OK")),
        "the bot waits for the person"
    );
    assert_eq!(shows(&rows[..4], json!({"status": "idle"})), (0, None));
    assert_eq!(
        shows(&rows[..4], run("working", 6)),
        (0, None),
        "attn started the run after the person's last message"
    );
    assert_eq!(
        shows(&rows[..4], run("working", 3)),
        (3, None),
        "the person wrote in a run that attn started"
    );
    assert_eq!(
        shows(
            &rows[..4],
            queued(json!({"author": {"id": "me", "name": "Me"}, "text": "Hi"}))
        ),
        (3, None),
        "the person's words wait in a run that attn started"
    );
    assert_eq!(
        shows(
            &rows[..4],
            queued(json!({"from": {"kind": "attn"}, "text": "Note"}))
        ),
        (0, None),
        "only attn's words wait"
    );
    assert_eq!(
        shows(&rows[..4], run("compacting", 6)),
        (0, Some("Compacting for"))
    );
    assert_eq!(
        shows(&rows[..4], with(run("working", 4), "background", task)),
        (3, Some("Running in the background"))
    );
    world.advance(Duration::from_secs(1));
    assert!(
        world.runtime_rests_for(Duration::from_secs(3)),
        "no line counts the seconds of a bot's work"
    );
}

#[test]
fn a_bots_chat_has_none_of_its_harnesss_controls_and_their_keys_lead_to_the_bots_page() {
    let mut ledger = bot("ledger", "Ledger", "s-ledger");
    ledger.instructions = "Keep totals concise.".into();
    let initial = |failure: Option<&str>| {
        with_bots(
            InitialStateMessage {
                selected_profile_id: Some(ProfileID::new("work")),
                profiles: Some(vec![Profile {
                    id: ProfileID::new("work"),
                    name: "Work".into(),
                    current_desktop_id: "work/desktop_1".into(),
                    ..Profile::default()
                }]),
                desktops: Some(vec![bot_desktop("s-ledger", "Ledger", &[], 1)]),
                sessions: Some(vec![Session {
                    failure: failure.map(attn_protocol::ChatFailureKind::from_wire),
                    ..bot_session("s-ledger", "ledger", "Ledger", "idle")
                }]),
                bots: Some(vec![ledger.clone()]),
                ..InitialStateMessage::new()
            },
            true,
        )
    };
    let start = |failure: Option<&str>| {
        let mut world =
            World::start_sized(Daemon::scripted().state(initial(failure)), (1600.0, 900.0));
        world.daemon.emit(HarnessCatalogMessage {
            harnesses: attn_testkit::built_in_harnesses(),
            ..HarnessCatalogMessage::new()
        });
        world.daemon.emit(the_bots_module());
        world.daemon.on("desktop_dock_tile", |request| {
            let tile = json!({
                "type": "tile",
                "tile_id": request["tile_id"],
                "tile_kind": request["tile_kind"],
                "tile_params": request["tile_params"],
            });
            arrangement(bot_desktop("s-ledger", "Ledger", &[tile], 2))
        });
        world.open_desktop();
        shows(
            &mut world,
            1,
            json!("idle"),
            json!([
                {"_tag": "user", "id": "u1", "entry": 1, "text": "Add the rent"},
                {"_tag": "end", "id": "e1", "entry": 2, "outcome": "failed", "harness": "claude",
                 "failure": {"kind": "rate_limited", "model": "claude-sonnet-4-6"}},
            ]),
        );
        world
    };
    fn shows(world: &mut World, seq: i64, status: Value, rows: Value) {
        let model = json!({"harness": "claude", "model": "claude-sonnet-4-6"});
        let permission = json!({"mode": "yolo", "modes": ["accept_edits", "yolo"]});
        let state = json!({"status": status, "bot": true, "model": model,
                           "permission": permission,
                           "context": 50_000, "contextWindow": 200_000,
                           "weeklyLimit": {"percent": 4, "resets_at": 4_000_000_000_i64},
                           "stopTarget": {"conversation": "c1", "entry": 1}});
        world.daemon.deliver(
            "wire-client/s-ledger",
            seq,
            true,
            &json!([{"_tag": "timeline",
                     "timeline": {"conversation": "c1", "rows": rows, "state": state}}]),
        );
        world.settle();
    }
    let chord = |key: &str| {
        let chord = rune::Chord::parse(key).expect("a chord");
        key_event(&chord)
    };
    type Way<'a> = (&'a str, &'a dyn Fn(&mut World));
    let ways: [Way; 4] = [
        ("the failure's step", &|world| {
            world.gesture(|app| app.click(Target::role("button").name("Choose another model")));
        }),
        ("the model's key", &|world| {
            world.gesture(|app| app.key(chord("mod+shift+m")));
        }),
        ("the permission mode's key", &|world| {
            world.gesture(|app| app.key(chord("mod+alt+y")));
        }),
        ("/model", &|world| {
            world.gesture(|app| app.type_text("/model"));
            world.gesture(|app| app.key(chord("enter")));
        }),
    ];
    for (name, go) in ways {
        let mut world = start(Some("rate_limited"));
        assert!(
            (world.screen())
                .find(Target::key("settings.route.chat.s-ledger"))
                .is_none(),
            "the message box names no model"
        );
        for control in ["permission", "meter", "week"] {
            assert!(
                (world.screen())
                    .find(Target::key(format!("tile.p-bot.chat.{control}")))
                    .is_none(),
                "the message box shows no {control}"
            );
        }
        assert_eq!(
            world
                .screen()
                .focused()
                .and_then(|node| node.key)
                .as_deref(),
            Some("tile.p-bot.chat.composer"),
            "typing goes to the bot"
        );
        go(&mut world);
        world.settle_until(name, |world| {
            (world.screen())
                .find(Target::role("button").name("Chat model: Claude Code · claude-sonnet-4-6"))
                .is_some()
        });
        assert!(!picker_open(&world), "{name} opens no model picker");
    }

    let mut world = start(None);
    world.daemon.on("chat_permission_mode", |request| {
        vec![json!({
            "event": "command_outcome",
            "request_id": request["request_id"],
            "outcome": "ok"
        })]
    });
    world.gesture(|app| app.click(Target::role("button").name("Open Ledger's details")));
    let permission = || Target::role("button").name("Permission mode: YOLO");
    world.settle_until("the bot page names the permission mode", |world| {
        world.screen().find(permission()).is_some()
    });
    world.gesture(|app| app.click(permission()));
    world.settle();
    world.gesture(|app| app.click(Target::key("chat.permission.accept_edits")));
    world.settle();
    let sent = &world.daemon.sent_of("chat_permission_mode")[0];
    assert_eq!(
        (&sent["session_id"], &sent["mode"]),
        (&json!("s-ledger"), &json!("accept_edits"))
    );

    let mut world = start(None);
    shows(
        &mut world,
        2,
        json!("working"),
        json!([
            {"_tag": "user", "id": "u1", "entry": 1, "text": "Add the rent"},
            {"_tag": "call", "id": "c1", "entry": 2, "kind": "execute", "name": "Bash",
             "subject": "ls", "status": "running", "approval": {"state": "waiting"}},
        ]),
    );
    let screen = world.screen().to_string();
    assert!(screen.contains("Needs your OK"), "{screen}");
    assert!(!screen.contains("1 call"), "{screen}");
}
