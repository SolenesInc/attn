//! The ids in what a module, a card or a surface draws copy and open what they name, everywhere but
//! in the sidebar, where the same screen only says them.

use std::collections::BTreeMap;
use std::time::Duration;

use attn_app::Action;
use attn_protocol::{
    Desktop, ModuleCommandOutcome, ModuleCommandRunResult, ModuleDataChange,
    ModuleDataChangedEvent, ModulePlace, ModuleScreen, ModuleSourceEvent,
    ProfileArrangementChangedMessage, ProfileID, RunModuleCommandResultEvent, Seed, TileAction,
    TilePoint, TileRequestMessage,
};
use attn_testkit::tree::{pane as leaf, row};
use attn_testkit::{Target, World, message};
use rune::{Key, Mods};
use serde_json::{Value, json};

use super::browser::press;
use super::copy_ids::{
    answer, click, click_at, click_holding, copied, copier, focused, key, letters, menu, middle,
    pick, right_click, right_click_at, tab_to, takes_copied,
};
use super::ledger::ledger_daemon;
use super::markdown_ids::opened_seeds;
use super::module_screens::says;
use super::terminal::{desktop, pane, profile, showing};
use super::terminal_ids::{
    BUILDER, BUILDER_SHORT, MAPPER_SHORT, SEED, agent, builder, held_accelerator, looks_up, mapped,
    mapper, resolves, sessions_shown,
};
use super::terminal_labels::{hold, labels_in};

const SHORT_ID: f32 = 90.0;

fn written() -> String {
    format!(
        "Read {SEED}, [the map](attn://seed/{SEED}), \
         [Heron](http://attn.localhost/#session/{BUILDER}) and [notes](https://example.test/notes)"
    )
}

fn script() -> String {
    SCRIPT
        .replace("MAPPER", MAPPER_SHORT)
        .replace("SHORT", BUILDER_SHORT)
        .replace("SEED", SEED)
        .replace("WRITTEN", &written())
}

const SCRIPT: &str = r#"
local ui = require("@rune/ui")
local rows, drags, links = 0, 0, 0
return {
	render = function()
		return ui.col({ grow = 1, minH = 0, gap = 12, pad = 12 }, {
			ui.text(`{rows} rows, {links} links, {drags} drags`, { key = "ids.said" }),
			ui.row({ key = "ids.row", role = "button", label = "The row", h = 30, gap = 8,
				onPress = function() rows += 1 end }, {
				ui.text("Built by SHORT today", { key = "ids.passive" }),
				ui.words("for SEED", { key = "ids.words" }),
			}),
			ui.text("Who mapped it: MAPPER", { key = "ids.cut", w = 90, truncate = true }),
			ui.rich({ "By ", { text = "SHORT", href = "https://example.test/own" } },
				{ key = "ids.own", onLink = function() links += 1 end }),
			ui.box({ key = "ids.handle", h = 30, onDrag = function(e)
				if e.phase == "up" then drags += 1 end
			end }, { ui.text("SEED", { key = "ids.dragged" }) }),
			ui.field({ key = "ids.field", label = "Seed" }),
			ui.editor({ key = "ids.read", readOnly = true, text = "WRITTEN" }),
		})
	end,
}
"#;

fn nodes() -> Value {
    let node = |k: &str, parent: &str, at: &str, p: Value| json!({"k": k, "parent": parent, "at": at, "p": p});
    json!({"nodes": {
        "card": node("card", "", "a0", json!({"actions": {"press": "take"}})),
        "passive": node("text", "card", "a0", json!({"text": format!("Built by {BUILDER_SHORT} today")})),
        "badge": node("badge", "card", "a1", json!({"text": SEED})),
        "left": node("col", "", "a3", json!({"drop": "move"})),
        "moved": node("card", "left", "a0", json!({"drag": true})),
        "says": node("text", "moved", "a0", json!({"text": format!("Map it with {MAPPER_SHORT}")})),
        "right": node("col", "", "a4", json!({"drop": "move", "head": "There"})),
        "typed": node("field", "", "a1", json!({"value": format!("about {MAPPER_SHORT}")})),
        "read": node("md", "", "a2", json!({"text": written()})),
    }})
}

#[derive(Clone, Copy, PartialEq)]
enum Drawn {
    Script,
    Surface,
}

#[derive(Clone, Copy, PartialEq)]
enum In {
    Tile,
    Sidebar,
}

fn source(drawn: Drawn, version: i64, script: String) -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "ids".into(),
        title: "Ids".into(),
        profile_id: ProfileID::new("work"),
        version,
        files: BTreeMap::from([("ids.luau".to_owned(), script)]),
        screens: vec![ModuleScreen {
            name: "ids".into(),
            place: ModulePlace::Sidebar,
            script: (drawn == Drawn::Script).then(|| "ids.luau".into()),
            surface: (drawn == Drawn::Surface).then(|| "ids".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

fn tile(id: &str, screen: &str) -> Value {
    let named = json!({"module": "ids", "screen": screen}).to_string();
    json!({"type": "tile", "tile_id": id, "tile_kind": "module", "tile_params": named})
}

/// The screen `drawn` in one place of a window that knows of an open agent, a closed one and a
/// seed.
fn world(drawn: Drawn, place: In) -> World {
    let mut state = showing(vec![pane("p0", "r-p0")], "daemon-1");
    state.sessions = Some(vec![agent("s1", "Reader"), builder()]);
    let settings = state.settings.get_or_insert_with(BTreeMap::new);
    settings.remove("sidebar.screen");
    match place {
        In::Sidebar => {
            settings.insert("sidebar.screen".into(), "ids/ids".into());
            settings.insert("queue_mode_enabled".into(), "true".into());
        }
        In::Tile => {
            let desktop = &mut state.desktops.as_mut().expect("desktops")[0];
            desktop.tree_json = row([leaf("p0"), tile("ids-tile", "ids")]).to_string();
        }
    }
    let daemon = ledger_daemon(state, vec![]);
    looks_up(
        &daemon,
        vec![Seed {
            step_slug: "map-uploader".into(),
            ..mapped()
        }],
    );
    resolves(&daemon, vec![mapper()]);
    daemon.on("run_module_command", |_| {
        message(RunModuleCommandResultEvent {
            success: true,
            result: Some(ModuleCommandRunResult {
                outcome: ModuleCommandOutcome::Ok,
                ..ModuleCommandRunResult::default()
            }),
            ..RunModuleCommandResultEvent::default()
        })
    });
    let mut world = World::start_sized(daemon, (1600.0, 1000.0));
    if place == In::Tile {
        world.open_desktop();
    }
    world.daemon.emit(source(drawn, 1, script()));
    world.daemon.emit(ModuleDataChangedEvent {
        module: "ids".into(),
        profile_id: ProfileID::new("work"),
        changes: vec![ModuleDataChange {
            path: vec!["ids".into()],
            value: Some(nodes()),
        }],
        ..ModuleDataChangedEvent::new()
    });
    world.settle_until("the screen draws its words", |world| {
        let words = format!("Built by {BUILDER_SHORT} today");
        texts(world).contains(&words)
    });
    world.settle();
    world
}

fn texts(world: &World) -> Vec<String> {
    let elements = world.runtime().elements().into_iter();
    elements.filter_map(|element| element.text).collect()
}

fn copiers(world: &World) -> Vec<String> {
    let screen = world.screen();
    let buttons = screen.all(Target::role("button")).into_iter();
    (buttons.filter_map(|button| button.name))
        .filter(|name| name.starts_with("Copy ag-") || name.starts_with("Copy s-"))
        .collect()
}

fn pressed(world: &World, drawn: Drawn) -> usize {
    match drawn {
        Drawn::Script => {
            let said = says(world, "ids.said").expect("the screen says its count");
            said.split(' ').next().unwrap().parse().unwrap()
        }
        Drawn::Surface => world.daemon.sent_of("run_module_command").len(),
    }
}

#[test]
fn the_ids_a_screen_or_a_surface_says_copy_and_open_in_a_tile_without_pressing_what_holds_them() {
    for drawn in [Drawn::Script, Drawn::Surface] {
        let mut world = world(drawn, In::Tile);
        for (short, said) in [
            (BUILDER_SHORT, "Session id copied"),
            (SEED, "Seed id copied"),
        ] {
            click(&mut world, short);
            assert_eq!(takes_copied(&mut world).as_deref(), Some(short));
            assert_eq!(answer(&world).as_deref(), Some(said));
        }
        assert_eq!(
            pressed(&world, drawn),
            0,
            "the row that holds them hears nothing"
        );

        right_click(&mut world, SEED);
        assert_eq!(menu(&world), ["Copy ID", "Open seed"]);
        pick(&mut world, Some("Copy ID"));
        assert_eq!(takes_copied(&mut world).as_deref(), Some(SEED));

        let [x, y, _, h] = letters(&world, BUILDER_SHORT);
        click_at(&mut world, (x - 20.0, y + h / 2.0), Mods::default());
        world.settle();
        assert_eq!(
            copied(&world).unwrap_or_default(),
            "",
            "other words do not copy"
        );
        assert_eq!(pressed(&world, drawn), 1, "and press what holds them");

        click_holding(&mut world, SEED, held_accelerator());
        world.settle();
        assert_eq!(copied(&world).unwrap_or_default(), "");
        assert_eq!(pressed(&world, drawn), 1);
        assert!(opened_seeds(&world).iter().eq([SEED]), "the seed opens");
    }
}

#[test]
fn the_keyboard_copies_and_opens_an_id_a_screen_says() {
    let mut world = world(Drawn::Script, In::Tile);
    world.listen_as_screen_reader();
    click(&mut world, SEED);
    takes_copied(&mut world);
    world.said();
    tab_to(&mut world, BUILDER_SHORT);
    key(&mut world, Key::Enter, Mods::default());
    assert_eq!(takes_copied(&mut world).as_deref(), Some(BUILDER_SHORT));
    let said = format!("Session id copied, {BUILDER_SHORT}");
    assert_eq!(world.said(), Some(said));
    assert_eq!(focused(&world), Some(format!("Copy {BUILDER_SHORT}")));
    key(&mut world, Key::Enter, held_accelerator());
    world.settle();
    assert_eq!(
        copied(&world).unwrap_or_default(),
        "",
        "opening copies nothing"
    );
    assert_eq!(sessions_shown(&world), [BUILDER]);
    assert_eq!(pressed(&world, Drawn::Script), 0);
}

#[test]
fn a_screen_reader_hears_of_the_id_in_a_button_that_the_keyboard_reaches() {
    let mut world = world(Drawn::Script, In::Tile);
    let button = r#"
local ui = require("@rune/ui")
local presses = 0
return { render = function()
	return ui.col({ grow = 1, gap = 12 }, {
		ui.text(`{presses} presses`, { key = "ids.said" }),
		ui.button({ key = "ids.button", label = "Review SEED first", onPress = function() presses += 1 end }),
	})
end }"#;
    let button = button.replace("SEED", SEED);
    world.daemon.emit(source(Drawn::Script, 2, button));
    world.settle_until("the button draws", |world| {
        says(world, "ids.said").as_deref() == Some("0 presses")
    });
    let said = middle(world.screen().bounds(Target::key("ids.said")).unwrap());
    click_at(&mut world, said, Mods::default());
    tab_to(&mut world, SEED);
    key(&mut world, Key::Enter, Mods::default());
    assert_eq!(takes_copied(&mut world).as_deref(), Some(SEED));
    assert_eq!(pressed(&world, Drawn::Script), 0);
}

#[test]
fn a_tile_without_the_keyboard_still_gives_its_ids_to_letters_and_to_a_screen_reader() {
    for drawn in [Drawn::Script, Drawn::Surface] {
        let mut world = world(drawn, In::Tile);
        world.listen_as_screen_reader();
        assert!(copiers(&world).contains(&format!("Copy {SEED}")));
        for (role, name) in [
            ("button", format!("Copy {SEED}")),
            ("link", SEED.to_owned()),
        ] {
            world.gesture(|app| {
                let click = rune::a11y::Action::Click;
                let took = app
                    .runtime
                    .accessibility_action_by_role(role, &name, click, None);
                assert_eq!(took, Ok(true), "{name}");
            });
            assert_eq!(takes_copied(&mut world).as_deref(), Some(SEED), "{name}");
        }
        assert_eq!(pressed(&world, drawn), 0);
        hold(&mut world);
        world.settle();
        let on_ids = world.screen().descendants(Target::key("words.1.hints"));
        let seed = "S Map the uploader, harvested";
        assert_eq!(labels_in(on_ids), [seed, seed], "the id and the named link");
    }
}

#[test]
fn moving_the_keyboard_to_a_tile_passes_over_its_ids_to_the_first_control() {
    let entered = |over: &str, control: &str| {
        let mut world = world(Drawn::Script, In::Tile);
        let script = ENTERED.replace("OVER", over).replace("CONTROL", control);
        let script = script.replace("WRITTEN", &format!("Mapped in {SEED}"));
        let script = script.replace("SEED", SEED);
        world.daemon.emit(source(Drawn::Script, 2, script));
        world.settle_until("the ids act", |world| {
            copiers(world).len() + links(world) > 0
        });
        press(&mut world, Action::TerminalFocusRight);
        world.settle();
        let first = focused(&world);
        for _ in 0..6 {
            if focused(&world).is_some_and(|name| name.contains(SEED)) {
                return first;
            }
            let back = Mods {
                shift: first.is_some(),
                ..Mods::default()
            };
            key(&mut world, Key::Tab, back);
            world.settle();
        }
        panic!(
            "Tab never reaches the id, over {over}: {:?}",
            focused(&world)
        );
    };
    let (text, markdown) = (
        r#"ui.text("Mapped in SEED")"#,
        r#"ui.editor({ key = "ids.md", readOnly = true, text = "WRITTEN" })"#,
    );
    let button = r#"ui.button({ label = "Review", onPress = function() end })"#;
    for over in [text, markdown] {
        assert_eq!(entered(over, button).as_deref(), Some("Review"), "{over}");
        assert_eq!(entered(over, r#"ui.text("Nothing here")"#), None, "{over}");
    }
}

#[test]
fn a_tile_that_comes_into_view_for_the_keyboard_of_another_has_it_at_its_first_control() {
    let mut world = world(Drawn::Script, In::Tile);
    let script = ENTERED
        .replace("OVER", r#"ui.text("Mapped in SEED")"#)
        .replace(
            "CONTROL",
            r#"ui.button({ label = "Review", onPress = function() end })"#,
        )
        .replace("SEED", SEED);
    let mut two = source(Drawn::Script, 2, script);
    two.screens.push(ModuleScreen {
        name: "other".into(),
        ..two.screens[0].clone()
    });
    world.daemon.emit(two);
    world.settle_until("the ids act", |world| !copiers(world).is_empty());
    for entered in ["ids-tile", "other-tile"] {
        let row_of = Target::key(format!("sidebar.tile.d1.{entered}"));
        let at = middle(world.screen().bounds(row_of).expect("the tile has a row"));
        click_at(&mut world, at, Mods::default());
        world.settle();
        world.daemon.emit(ProfileArrangementChangedMessage {
            profile: profile(),
            desktops: vec![Desktop {
                active_pane_id: entered.into(),
                tree_json: row([
                    leaf("p0"),
                    tile("ids-tile", "ids"),
                    tile("other-tile", "other"),
                ])
                .to_string(),
                ..desktop(vec![pane("p0", "r-p0")])
            }],
            ..ProfileArrangementChangedMessage::new()
        });
        world.settle();
        world.advance(Duration::from_secs(2));
        assert_eq!(focused(&world).as_deref(), Some("Review"), "{entered}");
    }
}

const ENTERED: &str = r#"
local ui = require("@rune/ui")
return { render = function()
	return ui.col({ grow = 1, gap = 12 }, { OVER, CONTROL })
end }"#;

fn links(world: &World) -> usize {
    world.screen().all(Target::role("link")).len()
}

#[test]
fn markdown_that_a_screen_or_a_surface_shows_copies_ids_and_opens_both_forms_of_address() {
    for drawn in [Drawn::Script, Drawn::Surface] {
        let mut world = world(drawn, In::Tile);
        let bounds = |world: &World, href: &str| {
            middle(world.screen().bounds(Target::key(href)).expect(href))
        };
        let id = bounds(&world, &format!("attn-seed:{SEED}"));
        click_at(&mut world, id, Mods::default());
        world.settle();
        assert_eq!(takes_copied(&mut world).as_deref(), Some(SEED));
        for (href, short, opens) in [
            (format!("attn://seed/{SEED}"), SEED, "Open seed"),
            (
                format!("http://attn.localhost/#session/{BUILDER}"),
                BUILDER_SHORT,
                "Open agent",
            ),
        ] {
            let name = bounds(&world, &href);
            right_click_at(&mut world, name);
            assert_eq!(menu(&world), ["Copy ID", opens]);
            pick(&mut world, Some("Copy ID"));
            assert_eq!(takes_copied(&mut world).as_deref(), Some(short));
            click_at(&mut world, name, Mods::default());
            world.settle();
            assert_eq!(copied(&world).unwrap_or_default(), "", "a name opens");
        }
        assert_eq!(opened_seeds(&world), [SEED]);
        assert_eq!(sessions_shown(&world), [BUILDER]);
        let notes = bounds(&world, "https://example.test/notes");
        click_at(&mut world, notes, Mods::default());
        world.settle();
        assert_eq!(world.opened_links(), ["https://example.test/notes"]);
    }
}

#[test]
fn a_cut_label_a_scripts_own_link_and_typed_text_keep_what_they_did() {
    let mut world = world(Drawn::Script, In::Tile);
    let cut = world.screen().bounds(Target::key("ids.cut")).unwrap();
    assert_eq!(cut[2], SHORT_ID);
    assert!(
        world.screen().find(copier(MAPPER_SHORT)).is_none(),
        "no letters of an id that the label cuts off act"
    );
    let own = middle(
        world
            .screen()
            .bounds(Target::key("https://example.test/own"))
            .unwrap(),
    );
    click_at(&mut world, own, Mods::default());
    world.settle();
    assert_eq!(
        says(&world, "ids.said").as_deref(),
        Some("0 rows, 1 links, 0 drags")
    );
    assert_eq!(copied(&world).unwrap_or_default(), "");

    let before = copiers(&world);
    let field = Target::role("text-input").name("Seed");
    world.gesture(|app| app.click(field));
    world.gesture(|app| app.type_text(SEED));
    world.settle();
    assert_eq!(copiers(&world), before, "what the person types is theirs");
    assert!(world.runtime_is_at_rest());
}

#[test]
fn in_the_sidebar_the_same_screen_or_surface_only_says_its_ids() {
    for drawn in [Drawn::Script, Drawn::Surface] {
        let mut world = world(drawn, In::Sidebar);
        assert_eq!(copiers(&world), Vec::<String>::new());
        assert!(
            world.runtime().links("attn-").is_empty(),
            "no bare id is a link"
        );
        assert!(
            world.daemon.sent_of("garden_seeds_lookup").is_empty(),
            "the sidebar asks the home about no id"
        );
        let screen = world.screen();
        let row = match drawn {
            Drawn::Script => screen.bounds(Target::key("ids.passive")),
            Drawn::Surface => screen.bounds(Target::key("sidebar/ids.ids/passive")),
        };
        let words = middle(row.expect("the label shows"));
        right_click_at(&mut world, words);
        assert!(menu(&world).is_empty());
        click_at(&mut world, words, Mods::default());
        world.settle();
        assert_eq!(
            pressed(&world, drawn),
            1,
            "a press on the words is the row's"
        );
        let named = format!("attn://seed/{SEED}");
        let name = middle(world.screen().bounds(Target::key(named)).unwrap());
        right_click_at(&mut world, name);
        assert!(menu(&world).is_empty());
        click_at(&mut world, name, Mods::default());
        world.settle();
        assert_eq!(copied(&world).unwrap_or_default(), "");
        assert_eq!(answer(&world), None);
    }
}

#[test]
fn an_agents_press_on_an_id_presses_what_holds_it_and_never_copies() {
    let mut world = world(Drawn::Script, In::Tile);
    let (x, y) = middle(letters(&world, BUILDER_SHORT));
    let screen = world.screen();
    let [left, top, ..] = screen
        .bounds(Target::key("module.ids-tile.body"))
        .expect("the tile shows");
    let answered = world.agent_asks(TileRequestMessage {
        action: TileAction::Press,
        request_id: "press".into(),
        desktop_id: "d1".into(),
        tile_id: "ids-tile".into(),
        at: Some(TilePoint {
            x: f64::from(x - left),
            y: f64::from(y - top),
        }),
        ..TileRequestMessage::new()
    });
    assert_eq!(answered.expect("an answer")["success"], true);
    world.settle();
    assert_eq!(copied(&world).unwrap_or_default(), "");
    assert_eq!(answer(&world), None);
    assert_eq!(pressed(&world, Drawn::Script), 1);
}

fn drag(world: &mut World, from: (f32, f32), to: (f32, f32)) {
    world.gesture(|app| app.runtime.pointer_down(from.0, from.1));
    for step in 1..=10 {
        let part = step as f32 / 10.0;
        let (x, y) = (
            from.0 + (to.0 - from.0) * part,
            from.1 + (to.1 - from.1) * part,
        );
        world.gesture(|app| app.runtime.pointer_move(x, y));
    }
    world.gesture(|app| app.runtime.pointer_up(to.0, to.1));
    world.settle();
}

#[test]
fn a_drag_that_starts_on_an_id_takes_along_what_holds_it() {
    let mut surface = world(Drawn::Surface, In::Tile);
    let from = middle(letters(&surface, MAPPER_SHORT));
    let to = middle(
        surface
            .screen()
            .bounds(Target::key("ids-tile/ids.ids/right"))
            .expect("the column shows"),
    );
    drag(&mut surface, from, to);
    let ran = surface.daemon.sent_of("run_module_command");
    assert_eq!(ran.len(), 1);
    assert_eq!(ran[0]["command"], "move");
    assert_eq!(ran[0]["args"]["dragged"], "moved");
    assert_eq!(copied(&surface).unwrap_or_default(), "");

    let mut script = world(Drawn::Script, In::Tile);
    let from = middle(script.screen().bounds(Target::key("ids.dragged")).unwrap());
    drag(&mut script, from, (from.0 + 40.0, from.1));
    assert_eq!(
        says(&script, "ids.said").as_deref(),
        Some("0 rows, 0 links, 1 drags")
    );
    assert_eq!(copied(&script).unwrap_or_default(), "");
}

#[test]
fn an_ordinary_link_keeps_its_menu() {
    for drawn in [Drawn::Script, Drawn::Surface] {
        let menus = [In::Sidebar, In::Tile].map(|place| {
            let mut world = world(drawn, place);
            let notes = Target::key("https://example.test/notes");
            let at = middle(world.screen().bounds(notes).unwrap());
            right_click_at(&mut world, at);
            let shown = menu(&world);
            pick(&mut world, Some("Open Link"));
            assert_eq!(world.opened_links(), ["https://example.test/notes"]);
            right_click_at(&mut world, at);
            pick(&mut world, Some("Copy Link"));
            assert_eq!(
                copied(&world).as_deref(),
                Some("https://example.test/notes")
            );
            shown
        });
        assert_eq!(menus[0], menus[1]);
        assert_eq!(menus[1], ["Open Link", "Copy Link"]);
    }
}
