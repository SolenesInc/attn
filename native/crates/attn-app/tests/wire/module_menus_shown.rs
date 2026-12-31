use std::collections::BTreeMap;
use std::time::Duration;

use attn_protocol::{
    BotsUpdatedMessage, Desktop, DesktopPane, HarnessCatalogMessage, InitialStateMessage,
    ModuleScreen, ModuleSourceEvent, Profile, ProfileArrangementChangedMessage, ProfileID,
    RenameResultMessage, Session, SettingsUpdatedMessage, TileRequestMessage,
};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Daemon, Driver, Screen, Target, World, built_in_harnesses, key_event, message};
use serde_json::{Value, json};

use super::bots::{bot, with_bots};
use super::chat_tile::{arrange, chat_session, emit, idle, start_with, timeline};
use super::module_unseen::{ASKS_ATTN, FAR, OVER_THE_WINDOW, a_crew_member, a_pull_request};

const HOME_SESSION: &str = "sess-home";

fn popped(mut leaf: Value) -> Value {
    leaf["window"] = json!({"x": 60.0, "y": 60.0, "width": 900.0, "height": 700.0});
    leaf
}

fn module_tile() -> Value {
    json!({"type": "tile", "tile_id": "module-tile", "tile_kind": "module",
        "tile_params": json!({"module": "board", "screen": "far"}).to_string()})
}

/// Where the person sees a module's screen.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    CardInAChat,
    TileInItsOwnWindow,
    CardInAChatInItsOwnWindow,
}

/// The app with one module screen, and the window that shows it: none is the main window.
struct Shown {
    world: World,
    window: Option<String>,
    place: Place,
}

impl Shown {
    fn at(place: Place) -> Shown {
        let chat = Session {
            kind: attn_protocol::SessionKind::Chat,
            ..chat_session(None)
        };
        let daemon = Daemon::scripted();
        daemon.on("rename_session", |renamed| {
            message(RenameResultMessage {
                id: attn_protocol::SessionID::new(
                    renamed["session_id"].as_str().expect("an agent"),
                ),
                success: true,
                ..RenameResultMessage::new()
            })
        });
        let mut world = start_with(daemon, chat, |state| {
            let mut state = with_bots(state, true);
            (state.sessions.as_mut().expect("the chat")).push(Session {
                id: attn_protocol::SessionID::new(HOME_SESSION),
                profile_id: ProfileID::new("home"),
                kind: attn_protocol::SessionKind::Chat,
                ..chat_session(None)
            });
            (state.profiles.as_mut().expect("the profile")).push(Profile {
                id: ProfileID::new("home"),
                name: "Home".into(),
                ..Profile::default()
            });
            state
        });
        world.open_desktop();
        let mut settings = with_bots(InitialStateMessage::new(), true).settings;
        (settings.as_mut().expect("the settings with bots on")).extend([
            ("queue_mode_enabled".into(), "true".into()),
            ("projects_directory".into(), "/work".into()),
        ]);
        world.daemon.emit(SettingsUpdatedMessage {
            settings,
            ..SettingsUpdatedMessage::new()
        });
        world.daemon.emit(HarnessCatalogMessage {
            harnesses: built_in_harnesses(),
            ..HarnessCatalogMessage::new()
        });
        world.daemon.emit(a_pull_request());
        world.daemon.emit(a_crew_member());
        world.daemon.emit(BotsUpdatedMessage {
            profile_id: ProfileID::new("work"),
            bots: vec![bot("ledger", "Ledger", "chat-1")],
            ..BotsUpdatedMessage::new()
        });
        let module = module_tile();
        let tiles = match place {
            Place::CardInAChat => pane("c"),
            Place::TileInItsOwnWindow => row([pane("c"), popped(module)]),
            Place::CardInAChatInItsOwnWindow => row([pane("a"), popped(pane("c"))]),
        };
        arrange(&mut world, tiles, 2);
        let rows = match place {
            Place::TileInItsOwnWindow => json!([]),
            _ => json!([{"_tag": "card", "id": "card/k1", "entry": 1, "module": "board",
                "screen": "far", "text": "A card"}]),
        };
        emit(&mut world, 1, true, timeline(rows, idle()));
        let window = (world.tile_windows().first()).map(|window| window.key.clone());
        Shown {
            world,
            window,
            place,
        }
    }

    /// The home sends `script` as the next version of the screen.
    fn draws(&mut self, script: String) {
        let place = match self.place {
            Place::TileInItsOwnWindow => "tile",
            _ => "chat",
        };
        self.world.daemon.emit(ModuleSourceEvent {
            module: "board".into(),
            profile_id: ProfileID::new("work"),
            files: BTreeMap::from([("far.luau".to_owned(), script)]),
            screens: vec![ModuleScreen {
                name: "far".into(),
                place: attn_protocol::ModulePlace::from_wire(place),
                script: Some("far.luau".into()),
                ..ModuleScreen::default()
            }],
            ..ModuleSourceEvent::new()
        });
        self.world.settle();
    }

    fn screen(&self) -> Screen {
        match &self.window {
            Some(window) => self.world.tile_screen(window),
            None => self.world.screen(),
        }
    }

    fn gesture(&mut self, act: impl FnOnce(&mut Driver)) {
        match self.window.clone() {
            Some(window) => self.world.tile_gesture(&window, act),
            None => self.world.input_at_rest(act),
        }
    }

    fn focus(&self) -> Option<String> {
        self.screen().focused().and_then(|node| node.key)
    }

    /// How often each window built its view and painted.
    fn drawn(&self) -> Vec<(u64, u64)> {
        let tiles = self.window.iter().map(|key| self.world.tile_runtime(key));
        (std::iter::once(self.world.runtime()).chain(tiles))
            .map(|runtime| (runtime.stats.commits, runtime.paint_count()))
            .collect()
    }

    fn says(&self) -> Option<String> {
        let node = self.screen().find(Target::key("far.said"))?;
        node.name.or(node.value)
    }
}

fn far(place: Place, key: &str) -> Option<String> {
    let drawing = match place {
        Place::CardInAChat | Place::CardInAChatInItsOwnWindow => "sess-chat/card/k1",
        Place::TileInItsOwnWindow => "module-tile",
    };
    Some(attn_tile::part_key(drawing, key))
}

/// Whether `part` is drawn at its size, inside all of what holds it.
fn shows(screen: &Screen, holder: Target, part: &str) -> bool {
    let (Some(holder), Some(part)) = (screen.bounds(holder), screen.bounds(Target::key(part)))
    else {
        return false;
    };
    let [x, y, w, h] = part;
    let [left, top, width, height] = holder;
    w > 0.0 && h > 0.0 && x >= left && y >= top && x + w <= left + width && y + h <= top + height
}

fn opens_and_closes(place: Place) {
    let mut shown = Shown::at(place);
    for (part, first) in OVER_THE_WINDOW {
        shown.draws(FAR.replace("PART", part));
        let main = shown.world.screen().to_string();
        let said = |said: &str| Some(said.to_owned());
        let closed = |shown: &Shown, says: &str| {
            let screen = shown.screen();
            assert!(
                screen.find(Target::key(first)).is_none(),
                "{says}: {screen}"
            );
            assert_eq!(shown.says(), said(says), "{place:?} {first}");
        };
        let open = |shown: &mut Shown| {
            shown.gesture(|app| app.click(Target::key("far.opens")));
            let screen = shown.screen();
            let seen = shows(&screen, Target::key("window"), first);
            assert!(seen, "{place:?} {first} shows: {screen}");
            assert_eq!(
                shown.focus(),
                far(place, first),
                "{place:?} has the keyboard"
            );
            if shown.window.is_some() {
                let now = shown.world.screen().to_string();
                assert!(now == main, "the main window draws nothing of it: {now}");
            }
        };

        open(&mut shown);
        shown.gesture(|app| app.press("escape"));
        closed(&shown, "1 presses, 0 picks, 1 dismissals");

        let [x, y, w, h] = (shown.screen().bounds(Target::key("far.opens"))).expect("the button");
        open(&mut shown);
        shown.gesture(|app| app.click_at((x + w / 2.0, y + h / 2.0)));
        closed(&shown, "2 presses, 0 picks, 2 dismissals");

        open(&mut shown);
        shown.gesture(|app| app.click(Target::key(first)));
        closed(&shown, "3 presses, 1 picks, 2 dismissals");
    }
}

#[test]
fn what_a_card_in_a_chat_opens_shows_with_the_press_and_takes_the_keyboard() {
    opens_and_closes(Place::CardInAChat);
}

#[test]
fn what_a_module_tile_in_its_own_window_opens_shows_there_and_takes_the_keyboard() {
    opens_and_closes(Place::TileInItsOwnWindow);
}

#[test]
fn what_a_card_opens_shows_in_the_window_its_chat_has_of_its_own() {
    opens_and_closes(Place::CardInAChatInItsOwnWindow);
}

#[test]
fn a_menu_left_open_draws_no_frames() {
    let minute = Duration::from_secs(60);
    let (menu, first) = OVER_THE_WINDOW[0];
    for place in [Place::CardInAChat, Place::TileInItsOwnWindow] {
        let mut shown = Shown::at(place);
        shown.draws(FAR.replace("PART", menu));
        shown.world.advance(minute);
        shown.gesture(|app| app.click(Target::key("far.opens")));
        shown.world.advance(minute);
        assert_eq!(shown.focus(), far(place, first), "{place:?}");

        let before = shown.drawn();
        for _ in 0..10 {
            shown.world.advance(Duration::from_secs(1));
        }
        assert_eq!(shown.drawn(), before, "{place:?}");
        assert!(shown.world.runtime_is_at_rest(), "{place:?}");
        assert!(shown.world.tile_windows_are_at_rest(), "{place:?}");
    }
}

/// A command that opens attn's own menu or dialog in `holder`, from its `first` part to its
/// `last`, and what a click on the last sends the home: nothing when it is empty.
struct Opens {
    command: &'static str,
    holder: fn() -> Target,
    first: &'static str,
    last: &'static str,
    sends: &'static str,
}

const fn opens(
    command: &'static str,
    holder: fn() -> Target,
    (first, last): (&'static str, &'static str),
    sends: &'static str,
) -> Opens {
    Opens {
        command,
        holder,
        first,
        last,
        sends,
    }
}

fn menu() -> Target {
    Target::role("menu")
}

fn dialog() -> Target {
    Target::role("dialog")
}

fn picker() -> Target {
    Target::key("settings.route-picker")
}

fn renames() -> Target {
    Target::key("session.rename")
}

const NEW_SESSION: Opens = opens(
    r#""pr.newSession", { id = "pr-1" }"#,
    menu,
    ("harness-menu.claude", "harness-menu.codex"),
    "fetch_pr_details",
);

const RENAME: Opens = opens(
    r#""session.rename", { id = "sess-chat" }"#,
    renames,
    ("session.rename.field", "session.rename.save"),
    "rename_session",
);

const ATTNS_OWN: [Opens; 7] = [
    NEW_SESSION,
    RENAME,
    opens(
        r#""pr.chooseHarness", { id = "pr-1", anchor = "far.opens" }"#,
        menu,
        ("harness-menu.claude", "harness-menu.codex"),
        "fetch_pr_details",
    ),
    opens(
        r#""pr.merge", { id = "pr-1" }"#,
        dialog,
        ("home.prs.merge.cancel", "home.prs.merge.confirm"),
        "merge_pr",
    ),
    opens(
        r#""chat.model", { id = "sess-chat", anchor = "far.opens" }"#,
        picker,
        (
            "settings.route-picker.filter",
            "settings.route-picker.filter",
        ),
        "",
    ),
    opens(
        r#""session.snooze", { id = "sess-chat" }"#,
        menu,
        ("snooze.menu.snooze.30m", "snooze.menu.snooze.30m"),
        "snooze_turn",
    ),
    opens(
        r#""bot.remove", { bot = "ledger" }"#,
        dialog,
        ("remove_bot.cancel", "remove_bot.confirm"),
        "bot_remove",
    ),
];

#[test]
fn attns_own_menus_and_dialogs_open_in_the_window_whose_module_screen_asks_for_them() {
    asks_for(Place::TileInItsOwnWindow, &ATTNS_OWN);
}

#[test]
fn attns_own_menus_open_over_the_middle_of_a_card_that_names_no_part_for_them() {
    asks_for(Place::CardInAChat, &[NEW_SESSION]);
    asks_for(Place::CardInAChatInItsOwnWindow, &[NEW_SESSION, RENAME]);
}

#[test]
fn attns_own_menus_stand_over_the_middle_of_what_they_open_over() {
    for (command, menu, over) in [
        (
            r#""session.snooze", { id = "sess-chat" }"#,
            "snooze.menu.snooze-menu",
            "tile.c",
        ),
        (
            NEW_SESSION.command,
            "harness-menu-menu",
            "tile.sess-chat/card/k1.render",
        ),
    ] {
        let mut shown = Shown::at(Place::CardInAChat);
        shown.draws(ASKS_ATTN.replace("COMMAND", command));
        shown.gesture(|app| app.click(Target::key("far.opens")));
        let [[x, y], [middle, center]] = [menu, over].map(|key| {
            let [x, y, w, h] = shown.world.rect(key);
            [x + w / 2.0, y + h / 2.0]
        });
        assert!(
            (x - middle).abs() < 1.0 && (y - center).abs() < 1.0,
            "{command}: {x}, {y} over {middle}, {center}"
        );
    }
}

fn asks_for(place: Place, commands: &[Opens]) {
    let mut shown = Shown::at(place);
    for &Opens {
        command,
        holder,
        first,
        last,
        sends,
    } in commands
    {
        let sent_before = shown.world.daemon.sent_of(sends).len();
        shown.draws(ASKS_ATTN.replace("COMMAND", command));
        let main = shown.world.screen().to_string();
        let open = |shown: &mut Shown| {
            shown.gesture(|app| app.click(Target::key("far.opens")));
            let screen = shown.screen();
            let seen = shows(&screen, holder(), first) && shows(&screen, holder(), last);
            assert!(seen, "{place:?} {command}: {screen}");
            let focus = shown.focus();
            let holds = (screen.descendants(holder()).into_iter())
                .any(|node| node.key.is_some() && node.key == focus);
            assert!(holds, "{place:?} {command} has the keyboard: {focus:?}");
            if shown.window.is_some() {
                let now = shown.world.screen().to_string();
                assert!(now == main, "{command} in the main window: {now}");
            }
        };
        let closed = |shown: &Shown| {
            let screen = shown.screen();
            let gone = screen.find(Target::key(first)).is_none();
            assert!(gone, "{place:?} {command}: {screen}");
        };

        open(&mut shown);
        shown.gesture(|app| app.press("escape"));
        closed(&shown);
        if sends.is_empty() {
            continue;
        }

        open(&mut shown);
        if command == RENAME.command {
            shown.gesture(|app| app.type_text("Ash"));
        }
        shown.gesture(|app| app.click(Target::key(last)));
        closed(&shown);
        let sent = shown.world.daemon.sent_of(sends).len();
        assert_eq!(sent, sent_before + 1, "{place:?} {command} sends {sends}");
    }
}

#[test]
fn what_only_the_main_window_draws_opens_there_from_a_module_screen_in_another_window() {
    for place in [Place::TileInItsOwnWindow, Place::CardInAChatInItsOwnWindow] {
        for (command, opens) in [
            (
                r#""desktop.moveTo", { id = "sess-chat" }"#,
                "palette.dialog",
            ),
            (
                r#""crew.details", { member = "scout" }"#,
                "crew.roster.scout",
            ),
        ] {
            let mut shown = Shown::at(place);
            shown.draws(ASKS_ATTN.replace("COMMAND", command));
            shown.gesture(|app| app.click(Target::key("far.opens")));
            let main = shown.world.screen();
            assert!(
                main.find(Target::key(opens)).is_some(),
                "{place:?} {command}: {main}"
            );
            assert_eq!(shown.says().as_deref(), Some("ok: -"), "{command}");

            let pop_out = rune::Chord::parse("mod+shift+o").expect("the pop out chord");
            shown.gesture(|app| app.key(key_event(&pop_out)));
            assert_eq!(
                shown.world.daemon.sent_of("desktop_bring_back_leaf").len(),
                1,
                "{place:?} {command} leaves the tile's window its keys"
            );
        }
    }
}

/// How the window that held the module's tile comes to hold a chat.
#[derive(Clone, Copy, Debug)]
enum Next {
    TileOfTheDesktop,
    TileOfAnotherProfile,
}

impl Next {
    /// The desktop and the tile the window holds next.
    fn holds(self) -> (&'static str, &'static str) {
        match self {
            Next::TileOfTheDesktop => ("work/desktop_1", "c"),
            Next::TileOfAnotherProfile => ("home/desktop_1", "h"),
        }
    }

    fn come(self, world: &mut World) {
        match self {
            Next::TileOfTheDesktop => {
                arrange(world, row([pane("c"), module_tile()]), 3);
                assert!(!world.tile_windows()[0].shown, "the tile went back");
                arrange(world, row([popped(pane("c")), module_tile()]), 4);
            }
            Next::TileOfAnotherProfile => {
                let (desktop, tile) = self.holds();
                world.daemon.emit(ProfileArrangementChangedMessage {
                    profile: Profile {
                        id: ProfileID::new("home"),
                        name: "Home".into(),
                        current_desktop_id: desktop.into(),
                        ..Profile::default()
                    },
                    desktops: vec![Desktop {
                        id: desktop.into(),
                        profile_id: ProfileID::new("home"),
                        order_key: "1".into(),
                        tree_json: row([pane("b"), popped(pane(tile))]).to_string(),
                        active_pane_id: tile.into(),
                        panes: vec![DesktopPane {
                            desktop_id: desktop.into(),
                            pane_id: tile.into(),
                            session_id: attn_protocol::SessionID::new(HOME_SESSION),
                            kind: attn_protocol::LayoutPaneKind::Chat,
                            ..DesktopPane::default()
                        }],
                        revision: 2,
                        ..Desktop::default()
                    }],
                    ..ProfileArrangementChangedMessage::new()
                });
                world.settle();
                let courier = format!("wire-client/{HOME_SESSION}");
                (world.daemon).deliver(&courier, 1, true, &timeline(json!([]), idle()));
                world.settle();
            }
        }
    }
}

#[test]
fn a_tile_window_used_again_shows_nothing_that_its_last_tile_had_open() {
    let mut left = Vec::new();
    for next in [Next::TileOfTheDesktop, Next::TileOfAnotherProfile] {
        for opens in ATTNS_OWN
            .iter()
            .filter(|o| o.command != NEW_SESSION.command)
        {
            let mut shown = Shown::at(Place::TileInItsOwnWindow);
            shown.draws(ASKS_ATTN.replace("COMMAND", opens.command));
            shown.gesture(|app| app.click(Target::key("far.opens")));
            let open = shown.screen().find(Target::key(opens.first)).is_some();
            assert!(open, "{}: {}", opens.command, shown.screen());

            let window = shown.window.clone().expect("the tile's own window");
            next.come(&mut shown.world);
            let windows = shown.world.tile_windows();
            let (desktop, tile) = next.holds();
            let holds = Some((desktop.to_owned(), tile.to_owned()));
            assert_eq!(windows.len(), 1, "{windows:?}");
            assert_eq!((&windows[0].key, &windows[0].showing), (&window, &holds));

            if let Err(why) = holds_only_its_chat(&mut shown, next, opens) {
                left.push(format!("{next:?} after {}: {why}", opens.command));
            }
        }
    }
    assert!(left.is_empty(), "{}", left.join("\n"));
}

fn holds_only_its_chat(shown: &mut Shown, next: Next, opens: &Opens) -> Result<(), String> {
    let (desktop, tile) = next.holds();
    if shown.screen().find(Target::key(opens.first)).is_some() {
        return Err(format!("{} is still drawn", opens.first));
    }

    shown.world.daemon.emit(TileRequestMessage {
        action: attn_protocol::TileAction::Shot,
        request_id: "covered".into(),
        desktop_id: desktop.into(),
        tile_id: tile.into(),
        ..TileRequestMessage::new()
    });
    shown.world.settle();
    let answers = shown.world.daemon.sent_of("tile_result");
    if let Some(refused) = answers.iter().find(|answer| !answer["refused"].is_null()) {
        return Err(format!("a shot of the tile is refused: {refused}"));
    }

    let composer = format!("tile.{tile}.chat.composer");
    if shown
        .screen()
        .find(Target::key(composer.as_str()))
        .is_none()
    {
        return Err("the chat did not open".to_owned());
    }
    shown.gesture(|app| app.click(Target::key(composer.as_str())));
    shown.gesture(|app| app.type_text("1 for the chat"));
    let typed = shown.screen().get(Target::key(composer.as_str())).value;
    if typed.as_deref() != Some("1 for the chat") {
        return Err(format!("the chat did not get the keys: {typed:?}"));
    }
    shown.gesture(|app| app.press("enter"));
    let sent = shown.world.daemon.sent_of("chat_send").len();
    if sent != 1 {
        return Err(format!("return sent {sent} messages to the chat"));
    }
    if !opens.sends.is_empty() && !shown.world.daemon.sent_of(opens.sends).is_empty() {
        return Err(format!("{} went to the home", opens.sends));
    }
    Ok(())
}
