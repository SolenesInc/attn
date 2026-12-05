use super::desktops::spotlit;
use attn_app::{Action, Binding, Keymap};
use attn_protocol::{Desktop, InitialStateMessage, Profile, ProfileArrangementChangedMessage};
use attn_testkit::tree::{below, pane, row, tile};
use attn_testkit::{Request, Target, World, key_event};
use rune::{Key, KeyEvent, Mods};
use serde_json::{Value, json};
use std::time::Duration;

pub(super) const HOME: &str = "work/home";

fn view(name: &str) -> Value {
    let mut tile = tile(&format!("tile-view-{name}"), "markdown");
    tile["tile_params"] = json!({ "view": name }).to_string().into();
    tile
}

fn desktops() -> Vec<Desktop> {
    vec![
        Desktop {
            id: HOME.into(),
            profile_id: "work".into(),
            kind: "home".into(),
            order_key: "a".into(),
            tree_json: row([below(view("attn"), view("sessions")), view("pull-requests")])
                .to_string(),
            active_pane_id: "tile-view-attn".into(),
            revision: 1,
            ..Desktop::default()
        },
        Desktop {
            id: "one".into(),
            profile_id: "work".into(),
            kind: "desktop".into(),
            shortcut_slot: Some(1),
            order_key: "b".into(),
            tree_json: row([pane("a"), pane("b")]).to_string(),
            active_pane_id: "a".into(),
            revision: 1,
            ..Desktop::default()
        },
    ]
}

pub(super) fn start(current: &str, queue: bool) -> World {
    start_with_desktops(current, queue, desktops())
}

fn start_with_desktops(current: &str, queue: bool, desktops: Vec<Desktop>) -> World {
    let daemon = super::palette::daemon(
        InitialStateMessage {
            selected_profile_id: Some("work".into()),
            profiles: Some(vec![Profile {
                id: "work".into(),
                name: "Work".into(),
                current_desktop_id: current.into(),
                ..Profile::default()
            }]),
            desktops: Some(desktops),
            settings: Some(
                [
                    ("views_enabled".to_owned(), "true".to_owned()),
                    ("queue_mode_enabled".to_owned(), queue.to_string()),
                ]
                .into_iter()
                .collect(),
            ),
            ..InitialStateMessage::new()
        },
        vec![],
    );
    let world = World::start_sized(daemon, (1600.0, 900.0));
    world.daemon.on("desktop_reset_home", |r: &Request| {
        json!({
            "event": "profile_action_result",
            "request_id": r["request_id"],
            "action": "desktop_reset_home",
            "success": true,
        })
    });
    world
}

fn press(world: &mut World, action: &Action) {
    let ev = match Keymap::from_setting(None, attn_testkit::platform()).binding(action) {
        Some(Binding::Chord(chord)) => key_event(&chord),
        other => panic!("{action:?} has no single chord: {other:?}"),
    };
    world.gesture(|app| app.key(ev));
    world.settle();
}

fn shown_desktops(world: &World) -> Vec<String> {
    world
        .daemon
        .sent_of("desktop_set_current")
        .into_iter()
        .filter_map(|r| r["desktop_id"].as_str().map(str::to_owned))
        .collect()
}

fn has(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

#[test]
fn the_app_opens_on_home_and_lists_it_with_the_desktops_in_place_of_the_desktop_sidebars_home_row()
{
    for queue in [false, true] {
        let world = start(HOME, queue);
        for name in ["attn", "sessions", "pull-requests"] {
            assert!(
                has(&world, &format!("tile.tile-view-{name}")),
                "queue={queue}: Home's {name} tile is not drawn"
            );
        }
        assert_eq!(
            has(&world, "sidebar.home"),
            queue,
            "queue={queue}: only the queue sidebar, which lists no desktops, keeps its Home row"
        );
    }
    let world = start(HOME, false);
    let line = world
        .screen()
        .get(Target::key(format!("sidebar.desktop.{HOME}")));
    assert_eq!(line.name.as_deref(), Some("Open Home"));
    assert!(!has(&world, &format!("sidebar.desktop.{HOME}.close")));
    assert!(!has(&world, &format!("sidebar.desktop.{HOME}.rename")));
}

#[test]
fn the_home_key_shows_the_home_desktop_and_the_first_digit_desktop_1() {
    let mut world = start("one", false);
    press(&mut world, &Action::SessionGoToDashboard);
    press(&mut world, &Action::DesktopSelect1);
    assert_eq!(
        shown_desktops(&world),
        vec![HOME.to_owned(), "one".to_owned()]
    );
}

#[test]
fn the_queue_sidebars_home_row_shows_the_home_desktop() {
    let mut world = start("one", true);
    world.gesture(|app| app.click(Target::key("sidebar.home")));
    world.settle();
    assert_eq!(shown_desktops(&world), vec![HOME.to_owned()]);
}

#[test]
fn the_palette_puts_home_back_to_its_default_and_offers_no_close_on_home() {
    let mut world = start(HOME, false);
    press(&mut world, &Action::UiCommandPalette);
    world.gesture(|app| app.type_text("desktop"));
    world.settle();
    assert!(
        has(&world, "palette.row.command:put-home-back")
            && !has(&world, "palette.row.command:close-desktop"),
        "the palette offers {:?} on Home",
        super::palette::titles(&world)
    );
    world.gesture(|app| {
        app.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        })
    });
    press(&mut world, &Action::UiCommandPalette);
    world.gesture(|app| app.type_text("Put Home back"));
    world.gesture(|app| {
        app.key(KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        })
    });
    world.settle();
    let sent: Vec<Value> = world
        .daemon
        .sent_of("desktop_reset_home")
        .into_iter()
        .map(|r| r["profile_id"].clone())
        .collect();
    assert_eq!(sent, vec![json!("work")]);
}

#[test]
fn home_draws_nothing_while_nothing_changes() {
    let mut world = start(HOME, false);
    world.advance(Duration::from_secs(5));
    let (commits, paints) = (world.runtime().stats.commits, world.runtime().stats.paints);
    for _ in 0..60 {
        world.advance(Duration::from_secs(1));
    }
    assert_eq!(
        (world.runtime().stats.commits, world.runtime().stats.paints),
        (commits, paints),
        "Home drew frames in a minute with nothing changing"
    );
}

#[test]
fn homes_stack_divider_goes_to_either_end_and_each_view_keeps_its_header_whole() {
    let mut world = start(HOME, false);
    let presented = |world: &World, key: &str| world.runtime().presented(key).unwrap().0;
    let header_whole = |world: &World, leaf: &str| {
        let [_, y, _, h] = presented(world, &format!("tile.{leaf}"));
        let [_, top, _, tall] = presented(world, &format!("tile.{leaf}.header"));
        (h, top >= y && top + tall <= y + h + 0.5)
    };
    let [x, top, _, _] = presented(&world, "tile.tile-view-attn");
    let [_, y, _, h] = presented(&world, "tile.tile-view-sessions");
    let at = x + 40.0;

    for (to, squeezed) in [
        ((at, y + h - 1.0), "tile-view-sessions"),
        ((at, top + 1.0), "tile-view-attn"),
    ] {
        let divider = presented(&world, "divider.horizontal:tile-view-attn");
        let from = (at, divider[1] + divider[3] / 2.0);
        world.gesture(|app| {
            app.drag_from(from, to);
            app.release(to);
        });
        let (height, whole) = header_whole(&world, squeezed);
        assert!(
            height < 100.0,
            "{squeezed} goes past where a 320pt floor stopped it: {height}"
        );
        assert!(whole, "{squeezed} keeps its header whole at {height}pt");
    }
}

/// The space between `left` and the tile beside it to its right, `right`.
fn gap(world: &World, left: &str, right: &str) -> f32 {
    let rect = |leaf: &str| {
        world
            .runtime()
            .presented(&format!("tile.{leaf}"))
            .unwrap_or_else(|| panic!("{leaf} is on screen"))
            .0
    };
    let ([x, _, w, _], [next, ..]) = (rect(left), rect(right));
    next - (x + w)
}

/// How far `leaf` stands in from the tile area's left and top edges.
fn gutter(world: &World, leaf: &str) -> [f32; 2] {
    let rect = |key: &str| {
        world
            .runtime()
            .presented(key)
            .unwrap_or_else(|| panic!("{key} is on screen"))
            .0
    };
    let ([x, y, ..], [left, top, ..]) = (rect(&format!("tile.{leaf}")), rect("tiles.column"));
    [x - left, y - top]
}

/// Whether the sidebar and the title bar draw a line against the tiles.
fn lines(world: &World) -> (bool, bool) {
    let ruled = |key: &str| {
        world
            .runtime()
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is drawn"))
            .border_color
            .is_some()
    };
    (ruled("sidebar"), ruled("titlebar"))
}

#[test]
fn home_has_island_tiles_without_the_spotlight_and_other_desktops_take_the_tile_look_chosen_in_settings_or_the_palette()
 {
    for queue in [false, true] {
        let mut home = start(HOME, queue);
        home.advance(Duration::from_secs(1));
        assert_eq!(
            (
                gap(&home, "tile-view-attn", "tile-view-pull-requests"),
                gutter(&home, "tile-view-attn"),
                spotlit(&home),
                lines(&home),
            ),
            (8.0, [8.0, 8.0], vec![], (false, false)),
            "queue={queue}: Home's tiles are islands, as far from the tile area's edges as from \
             each other, with no spotlight corners and no line from the sidebar or the title bar"
        );
        assert!(home.runtime_is_at_rest());
    }

    let mut home = start(HOME, false);
    press(&mut home, &Action::NotebookOpenFullscreen);
    home.advance(Duration::from_secs(1));
    assert!(
        lines(&home).1,
        "a page that holds the window keeps the title bar's line over it"
    );

    let mut world = start("one", false);
    world.advance(Duration::from_secs(1));
    let flush = gap(&world, "a", "b");
    assert_eq!(
        (spotlit(&world), gutter(&world, "a"), lines(&world)),
        (vec!["a".to_owned()], [0.0, 0.0], (true, true)),
        "a flush desktop keeps the spotlight, meets the tile area's edges and keeps its lines"
    );

    press(&mut world, &Action::UiOpenSettings);
    world
        .automate("press", json!({"target": {"key": "settings.nav.general"}}))
        .unwrap();
    world
        .automate(
            "press",
            json!({"target": {"role": "radio-button", "name": "Islands"}}),
        )
        .unwrap();
    world
        .automate(
            "press",
            json!({"target": {"role": "button", "name": "Close"}}),
        )
        .unwrap();
    world.advance(Duration::from_secs(1));
    assert_eq!(
        (
            gap(&world, "a", "b") - flush,
            spotlit(&world),
            lines(&world)
        ),
        (8.0, vec![], (false, false)),
        "Islands in Settings sets the desktop's tiles apart and takes the spotlight's corners and \
         the lines against the tiles away"
    );

    super::palette::run_command(&mut world, "tile look: flush");
    world.advance(Duration::from_secs(1));
    assert_eq!(
        (gap(&world, "a", "b"), spotlit(&world), lines(&world)),
        (flush, vec!["a".to_owned()], (true, true))
    );

    super::palette::run_command(&mut world, "tile look: islands");
    world.advance(Duration::from_secs(1));
    assert_eq!(
        (gap(&world, "a", "b") - flush, spotlit(&world)),
        (8.0, vec![])
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn popping_out_the_last_island_restores_the_main_window_dividers() {
    let mut document = tile("doc", "markdown");
    document["tile_params"] = "/repo/plan.md".into();
    let mut desktops = desktops();
    desktops[1].tree_json = document.to_string();
    desktops[1].active_pane_id = "doc".into();

    let mut world = start_with_desktops("one", false, desktops.clone());
    super::palette::run_command(&mut world, "tile look: islands");
    world.advance(Duration::from_secs(1));
    assert!(has(&world, "tile.doc"));
    assert_eq!(lines(&world), (false, false));

    press(&mut world, &Action::TilePopOut);
    let requests = world.daemon.sent_of("desktop_pop_out_leaf");
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0]["leaf_id"], "doc");

    document["window"] = requests[0]["frame"].clone();
    desktops[1].tree_json = document.to_string();
    desktops[1].revision += 1;
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: "work".into(),
            name: "Work".into(),
            current_desktop_id: "one".into(),
            ..Profile::default()
        },
        desktops,
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    world.advance(Duration::from_secs(1));

    assert!(!has(&world, "tile.doc"));
    assert_eq!(lines(&world), (true, true));
    assert!(world.runtime_is_at_rest());
}
