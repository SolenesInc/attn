use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use attn_app::{Action, Binding, Keymap};
use attn_protocol::{
    CommandUsage, Desktop, DesktopPane, GetCommandUsageResultMessage, InitialStateMessage, Profile,
    ProfileArrangementChangedMessage, ProfileID, RecordCommandUsageResultMessage, Session,
    SettingsUpdatedMessage,
};
use attn_testkit::tree::{pane, row, tile};
use attn_testkit::{Daemon, Request, Target, World, key_event, message};
use serde_json::Value;

use super::queue::ago;

/// The sidebar beside the tile area, in points: a 1600-point window has 1360
/// for tiles.
const BESIDE_TILES: f32 = 240.0;

/// A window whose tile area is `area` points wide. A terminal column is 9 points, so the
/// narrowest width steps are 57 cols at 513px, 66 at 594, 76 at 684, 86 at 774, 100 at 900,
/// 120 at 1080 and 150 at 1350.
fn window(area: f32) -> (f32, f32) {
    (area + BESIDE_TILES, 900.0)
}

/// Two tiles fit at 57 and 66 cols, one from 76.
const TWO_FIT: f32 = 1348.0;
/// Three tiles fit at 57 and 66 cols, two at 76 to 100.
const THREE_FIT: f32 = 1848.0;
/// Four tiles fit at 57 cols, three at 66 and 76, two at 86 and 100, one from 120.
const FOUR_FIT: f32 = 2100.0;

fn agent(desktop: &str, id: &str) -> DesktopPane {
    DesktopPane {
        desktop_id: desktop.into(),
        pane_id: id.into(),
        runtime_id: attn_protocol::TerminalID::new(format!("r-{id}")),
        session_id: attn_protocol::SessionID::new(format!("s-{id}")),
        title: format!("Agent {id}"),
        kind: attn_protocol::LayoutPaneKind::Agent,
    }
}

fn session(id: &str) -> Session {
    Session {
        id: attn_protocol::SessionID::new(format!("s-{id}")),
        label: format!("Agent {id}"),
        directory: format!("/work/{id}").into(),
        profile_id: ProfileID::new("work"),
        ..Session::default()
    }
}

/// A desktop on `slot` whose tree is `tree`, with an agent pane for each pane leaf.
fn desktop(slot: u32, active: &str, tree: Value) -> Desktop {
    let id = format!("work/desktop_{slot}");
    Desktop {
        id: id.clone(),
        profile_id: ProfileID::new("work"),
        name: format!("Desktop {slot}"),
        shortcut_slot: Some(slot as i64),
        order_key: format!("{slot}"),
        panes: pane_ids(&tree).iter().map(|p| agent(&id, p)).collect(),
        tree_json: tree.to_string(),
        active_pane_id: active.into(),
        revision: 1,
        ..Desktop::default()
    }
}

fn pane_ids(tree: &Value) -> Vec<String> {
    match tree["type"].as_str() {
        Some("pane") => vec![tree["pane_id"].as_str().unwrap().to_owned()],
        Some("split") => tree["children"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(pane_ids)
            .collect(),
        _ => vec![],
    }
}

/// Desktop 1 with `leaves` side by side, each a terminal pane unless it is a tree already.
fn tiles(active: &str, leaves: impl IntoIterator<Item = Value>) -> Desktop {
    desktop(1, active, row(leaves))
}

fn panes<'a>(ids: impl IntoIterator<Item = &'a str>) -> Vec<Value> {
    ids.into_iter().map(pane).collect()
}

/// A pane carrying a dragged width of `cols`, saved at a tile area of `area_cols` if given.
fn wanted(id: &str, cols: u32, area_cols: Option<u32>) -> Value {
    let mut leaf = pane(id);
    leaf["wanted_cols"] = cols.into();
    if let Some(area_cols) = area_cols {
        leaf["wanted_area_cols"] = area_cols.into();
    }
    leaf
}

/// A markdown document agent `owner` opened, which it asked to show `asked` more times.
fn document(id: &str, owner: &str, asked: u64) -> Value {
    let mut doc = tile(id, "markdown");
    doc["tile_session_id"] = format!("s-{owner}").into();
    doc["tile_params"] = format!("{{\"path\":\"/work/{id}.md\"}}").into();
    doc["show_requests"] = asked.into();
    doc
}

fn profile(current: &str) -> Profile {
    Profile {
        id: ProfileID::new("work"),
        name: "Work".into(),
        current_desktop_id: current.into(),
        ..Profile::default()
    }
}

/// The app in a window whose tile area is `area` wide, with `narrowest` cols as the narrowest
/// tile width and the agents in `waiting` owed a turn. The daemon stores each setting and each
/// desktop's own narrowest width the app sets and tells it back, and answers the palette's
/// history with none.
fn start_with(
    area: f32,
    narrowest: Option<&str>,
    desktops: Vec<Desktop>,
    waiting: &[&str],
) -> World {
    let mut world = World::start_sized(daemon(narrowest, desktops, waiting), window(area));
    world.open_desktop();
    world
}

fn daemon(narrowest: Option<&str>, desktops: Vec<Desktop>, waiting: &[&str]) -> Daemon {
    let sessions = desktops
        .iter()
        .flat_map(|d| d.panes.iter())
        .map(|p| {
            let id = p.pane_id.as_str();
            if waiting.contains(&id) {
                Session {
                    state: attn_protocol::SessionState::WaitingInput,
                    turn_owed: Some(true),
                    turn_opened_at: Some(ago(5)),
                    ..session(id)
                }
            } else {
                session(id)
            }
        })
        .collect();
    let daemon = Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![profile(&desktops[0].id)]),
        desktops: Some(desktops),
        sessions: Some(sessions),
        settings: narrowest
            .map(|cols| BTreeMap::from([("narrowest_tile_cols".to_owned(), cols.to_owned())])),
        ..InitialStateMessage::new()
    });
    let daemon = keeping_desktop_widths(daemon);
    daemon
        .on("set_setting", |r| {
            let setting = |k: &str| r[k].as_str().unwrap().to_owned();
            message(SettingsUpdatedMessage {
                settings: Some(BTreeMap::from([(setting("key"), setting("value"))])),
                ..SettingsUpdatedMessage::new()
            })
        })
        .on("get_command_usage", |r| {
            message(GetCommandUsageResultMessage {
                request_id: r["request_id"].as_str().unwrap().into(),
                profile_id: ProfileID::new(r["profile_id"].as_str().unwrap()),
                success: true,
                entries: Vec::<CommandUsage>::new(),
                ..GetCommandUsageResultMessage::new()
            })
        })
        .on("record_command_usage", |r| {
            message(RecordCommandUsageResultMessage {
                request_id: r["request_id"].as_str().unwrap().into(),
                success: true,
                ..RecordCommandUsageResultMessage::new()
            })
        });
    daemon
}

/// The daemon keeps each desktop's own narrowest width on the desktops it sends, and answers a
/// width the app sets with its last arrangement carrying it.
fn keeping_desktop_widths(daemon: Daemon) -> Daemon {
    let own = Arc::new(Mutex::new(BTreeMap::<String, i64>::new()));
    let last = Arc::new(Mutex::new(Value::Null));
    let daemon = daemon.rewriting({
        let (own, last) = (own.clone(), last.clone());
        move |m| {
            let profile = match m["event"].as_str() {
                Some("initial_state") => m["profiles"][0].clone(),
                Some("profile_arrangement_changed") => m["profile"].clone(),
                _ => return,
            };
            let own = own.lock().unwrap();
            for desktop in m["desktops"].as_array_mut().into_iter().flatten() {
                match desktop["id"].as_str().and_then(|id| own.get(id)) {
                    Some(cols) => desktop["narrowest_cols"] = (*cols).into(),
                    None => {
                        desktop.as_object_mut().unwrap().remove("narrowest_cols");
                    }
                }
            }
            *last.lock().unwrap() = serde_json::json!({
                "event": "profile_arrangement_changed",
                "profile": profile,
                "desktops": m["desktops"],
            });
        }
    });
    daemon.on("desktop_set_narrowest_cols", move |r| {
        let id = r["desktop_id"].as_str().unwrap().to_owned();
        match r["cols"].as_i64().unwrap() {
            0 => own.lock().unwrap().remove(&id),
            cols => own.lock().unwrap().insert(id, cols),
        };
        vec![
            last.lock().unwrap().clone(),
            serde_json::json!({
                "event": "profile_action_result",
                "action": "desktop_set_narrowest_cols",
                "success": true,
            }),
        ]
    });
    daemon
}

fn start(area: f32, narrowest: Option<&str>, desktops: Vec<Desktop>) -> World {
    start_with(area, narrowest, desktops, &[])
}

/// The daemon tells the app the profile's desktops and its current desktop.
fn arrange(world: &mut World, current: &str, desktops: Vec<Desktop>) {
    world.daemon.emit(arrangement(current, desktops));
    world.settle();
}

fn arrangement(current: &str, desktops: Vec<Desktop>) -> ProfileArrangementChangedMessage {
    ProfileArrangementChangedMessage {
        profile: profile(current),
        desktops,
        ..ProfileArrangementChangedMessage::new()
    }
}

/// The daemon changes desktop 1, the current desktop and the only one.
fn becomes(world: &mut World, desktop: Desktop) {
    arrange(world, "work/desktop_1", vec![desktop]);
}

fn press(world: &mut World, action: Action) {
    let ev = match Keymap::from_setting(None, attn_testkit::platform()).binding(&action) {
        Some(Binding::Chord(chord)) => key_event(&chord),
        other => panic!("{} has no single chord: {other:?}", action.id()),
    };
    world.gesture(|app| app.key(ev));
}

fn click(world: &mut World, key: &str) {
    let key = key.to_owned();
    world.gesture(|app| app.click(Target::key(key)));
}

/// Each command `cmd` the app sent, without its request id or name. The first
/// `desktop_set_current` is `start` opening the current desktop from home.
fn sent(world: &World, cmd: &str) -> Vec<Value> {
    let opening = usize::from(cmd == "desktop_set_current");
    world
        .daemon
        .sent_of(cmd)
        .into_iter()
        .skip(opening)
        .map(|mut r: Request| {
            r.as_object_mut().unwrap().remove("request_id");
            r.as_object_mut().unwrap().remove("cmd");
            r
        })
        .collect()
}

fn shown_leaf(world: &World) -> Vec<String> {
    sent(world, "desktop_show_leaf")
        .iter()
        .map(|r| r["leaf_id"].as_str().unwrap().to_owned())
        .collect()
}

fn notice(world: &World) -> Option<String> {
    world
        .screen()
        .find(Target::key("notice.text"))
        .and_then(|n| n.name)
}

fn shows(world: &World, leaf: &str) -> bool {
    let title = if leaf.starts_with("doc") {
        format!("{leaf}.md")
    } else {
        format!("Agent {leaf}")
    };
    world
        .screen()
        .find(Target::role("group").name(title))
        .is_some()
}

/// The leaves the screen shows, left to right.
fn screen(world: &World) -> Vec<String> {
    let mut shown: Vec<(f32, &str)> = ["a", "b", "c", "d", "e", "n", "doc", "late"]
        .into_iter()
        .filter(|leaf| shows(world, leaf))
        .map(|leaf| {
            let x = world
                .runtime()
                .presented(&format!("tile.{leaf}"))
                .unwrap_or_else(|| panic!("{leaf} is drawn"))
                .0[0];
            (x, leaf)
        })
        .collect();
    shown.sort_by(|a, b| a.0.total_cmp(&b.0));
    shown.into_iter().map(|(_, leaf)| leaf.to_owned()).collect()
}

fn off_screen(world: &World, leaf: &str) -> Option<String> {
    world
        .screen()
        .find(Target::key(format!("shelf.entry.{leaf}")))
        .filter(|n| {
            let said = n.value.as_deref().unwrap_or_default();
            !said.starts_with("current") && !said.starts_with("on screen")
        })
        .map(|n| n.value.unwrap_or_default())
}

fn keyboard(world: &mut World) -> Value {
    world
        .automate("state", serde_json::json!({"of": "window"}))
        .unwrap()["keyboard"]["pane"]
        .clone()
}

fn rest(world: &mut World) {
    world.advance(Duration::from_secs(10));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_width_saved_without_an_area_hides_neighbours_wherever_it_fits_and_gives_way_where_it_does_not()
{
    let mut world = start(
        FOUR_FIT,
        None,
        vec![tiles("a", [wanted("a", 180, None), pane("b"), pane("c")])],
    );
    assert_eq!(screen(&world), ["a"]);

    world.resize(window(THREE_FIT));
    assert_eq!(screen(&world), ["a"], "1620px still fits in 1848px");
    world.resize(window(TWO_FIT));
    assert_eq!(screen(&world), ["a", "b"], "1620px does not fit in 1348px");
    world.resize(window(FOUR_FIT));
    assert_eq!(screen(&world), ["a"]);
    assert!(sent(&world, "desktop_set_wanted_cols").is_empty());
    rest(&mut world);
}

fn typed(world: &World) -> Vec<(String, String)> {
    world
        .daemon
        .sent_of("pty_input")
        .iter()
        .map(|r| {
            (
                r["id"].as_str().unwrap().to_owned(),
                r["data"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

#[test]
fn keys_typed_right_after_a_click_on_an_entry_reach_its_tile_once_it_shows() {
    let mut world = start(TWO_FIT, None, vec![tiles("a", panes(["a", "b", "c", "d"]))]);

    click(&mut world, "shelf.entry.d");
    world.gesture(|app| app.type_text("x"));
    assert!(typed(&world).is_empty(), "{:?}", typed(&world));

    becomes(&mut world, tiles("d", panes(["a", "b", "c", "d"])));
    assert_eq!(
        super::desktops::ringing(&world),
        ["d"],
        "the shown tile rings"
    );
    assert_eq!(typed(&world), [("r-d".to_owned(), "x".to_owned())]);
    world.gesture(|app| app.type_text("y"));
    assert_eq!(
        typed(&world),
        [
            ("r-d".to_owned(), "x".to_owned()),
            ("r-d".to_owned(), "y".to_owned())
        ]
    );
    rest(&mut world);
}

#[test]
fn a_refused_send_to_the_shelf_brings_the_tile_back_and_names_the_failure() {
    let row = |active: &str| tiles(active, panes(["a", "b", "c", "d", "e"]));
    let mut world = start(TWO_FIT, Some("66"), vec![row("c")]);
    world.daemon.on("desktop_move_leaf", |r| {
        super::shelf_drags::refused(r, "refused")
    });
    assert_eq!(screen(&world), ["b", "c"]);

    press(&mut world, Action::ShelfSendToShelf);
    world.settle();
    assert_eq!(
        notice(&world).as_deref(),
        Some("Could not send that tile to the shelf: refused")
    );
    becomes(&mut world, row("d"));
    assert_eq!(screen(&world), ["c", "d"]);
    rest(&mut world);
}

#[test]
fn a_held_column_is_skipped_by_arrows_and_its_entry_shows_it() {
    let abc = |active: &str| tiles(active, panes(["a", "b", "c"]));
    let mut world = start(THREE_FIT, None, vec![abc("a")]);
    becomes(&mut world, abc("b"));

    press(&mut world, Action::ShelfSendToShelf);
    assert!(sent(&world, "desktop_move_leaf").is_empty());
    assert_eq!(shown_leaf(&world), ["c"]);
    becomes(&mut world, abc("c"));
    assert_eq!(screen(&world), ["a", "c"]);
    assert!(off_screen(&world, "b").is_some());

    press(&mut world, Action::TerminalFocusLeft);
    assert_eq!(shown_leaf(&world), ["c", "a"], "the arrow skips b");
    becomes(&mut world, abc("a"));

    click(&mut world, "shelf.entry.b");
    becomes(&mut world, abc("b"));
    assert_eq!(screen(&world), ["a", "b", "c"]);
    assert!(off_screen(&world, "b").is_none());
    rest(&mut world);
}

#[test]
fn an_unseen_document_goes_before_a_waiting_agent_for_the_jump_and_closing_it_restores_the_screen()
{
    let four = |active: &str| tiles(active, panes(["a", "b", "c", "d"]));
    let mut world = start_with(TWO_FIT, None, vec![four("a")], &["d"]);
    becomes(&mut world, four("b"));
    becomes(&mut world, four("c"));
    assert_eq!(screen(&world), ["b", "c"]);

    let with_doc = |active: &str| {
        tiles(
            active,
            [
                pane("a"),
                document("doc", "a", 0),
                pane("b"),
                pane("c"),
                pane("d"),
            ],
        )
    };
    becomes(&mut world, with_doc("c"));
    assert_eq!(screen(&world), ["b", "c"]);
    assert_eq!(
        off_screen(&world, "doc").as_deref(),
        Some("needs you, arrived")
    );

    press(&mut world, Action::SessionJumpToWaiting);
    assert_eq!(shown_leaf(&world), ["doc"], "the document goes before d");
    assert!(sent(&world, "desktop_move_leaf").is_empty());
    becomes(&mut world, with_doc("doc"));
    assert_eq!(screen(&world), ["doc", "b"]);

    press(&mut world, Action::SessionClose);
    assert_eq!(sent(&world, "desktop_remove_leaf")[0]["leaf_id"], "doc");
    becomes(&mut world, four("c"));
    assert_eq!(screen(&world), ["b", "c"]);
    rest(&mut world);
}

#[test]
fn the_tile_that_slides_into_a_closed_tiles_slot_takes_the_keyboard() {
    let four = |active: &str| tiles(active, panes(["a", "b", "c", "d"]));
    let mut world = start(TWO_FIT, None, vec![four("a")]);
    for active in ["d", "c", "b"] {
        becomes(&mut world, four(active));
    }
    assert_eq!(screen(&world), ["b", "c"]);
    world.gesture(|app| app.click(Target::role("group").name("Agent b")));
    assert_eq!(keyboard(&mut world), "b");

    press(&mut world, Action::SessionClose);
    assert_eq!(sent(&world, "desktop_close_tile")[0]["tile_id"], "b");
    becomes(&mut world, tiles("c", panes(["a", "c", "d"])));
    assert_eq!(screen(&world), ["c", "d"]);
    assert_eq!(keyboard(&mut world), "c");
    rest(&mut world);
}
