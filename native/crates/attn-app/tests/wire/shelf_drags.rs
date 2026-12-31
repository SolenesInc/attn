use std::collections::BTreeMap;
use std::time::Duration;

use attn_protocol::{
    CommandUsage, Desktop, DesktopPane, GetCommandUsageResultMessage, InitialStateMessage, Profile,
    ProfileActionResultMessage, ProfileArrangementChangedMessage, ProfileID,
    RecordCommandUsageResultMessage, Session,
};
use attn_testkit::tree::{below, pane, row};
use attn_testkit::{Answer, Daemon, Request, Target, World, message};
use serde_json::Value;

/// The sidebar beside the tile area, in points: a 1600-point window has 1360
/// for tiles.
const BESIDE_TILES: f32 = 240.0;
/// The title bar above the tile area, in points: a 900-point window
/// has tiles 860 tall.
const ABOVE_TILES: f32 = 40.0;

/// A window whose tile area is `area` points wide and 860 tall. A terminal column is 9
/// points, so the narrowest width steps are 57 cols at 513px, 66 at 594, 76 at 684, 86 at
/// 774, 100 at 900, 120 at 1080 and 150 at 1350.
fn window(area: f32) -> (f32, f32) {
    (area + BESIDE_TILES, 900.0)
}

/// Two tiles fit at 57 and 66 cols, one from 76.
const TWO_FIT: f32 = 1348.0;
/// Three tiles fit at 57 and 66 cols, two at 76 to 100.
const THREE_FIT: f32 = 1848.0;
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

pub(super) fn session(id: &str) -> Session {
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
pub(super) fn tiles(active: &str, leaves: impl IntoIterator<Item = Value>) -> Desktop {
    desktop(1, active, row(leaves))
}

pub(super) fn panes<'a>(ids: impl IntoIterator<Item = &'a str>) -> Vec<Value> {
    ids.into_iter().map(pane).collect()
}

pub(super) fn four(active: &str) -> Desktop {
    tiles(active, panes(["a", "b", "c", "d"]))
}

/// Desktop 2 with agent x alone on it.
fn other() -> Desktop {
    desktop(2, "x", pane("x"))
}

pub(super) fn profile(current: &str) -> Profile {
    Profile {
        id: ProfileID::new("work"),
        name: "Work".into(),
        current_desktop_id: current.into(),
        ..Profile::default()
    }
}

/// The app in a window of `size` points, with `narrowest` cols as the narrowest tile width.
/// The daemon answers the palette's history with none.
fn start_sized(size: (f32, f32), narrowest: Option<&str>, desktops: Vec<Desktop>) -> World {
    let sessions = desktops
        .iter()
        .flat_map(|d| d.panes.iter())
        .map(|p| session(&p.pane_id))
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
    daemon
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
    let mut world = World::start_sized(daemon, size);
    world.open_desktop();
    world
}

/// The app in a window whose tile area is `area` wide.
fn start(area: f32, narrowest: Option<&str>, desktops: Vec<Desktop>) -> World {
    start_sized(window(area), narrowest, desktops)
}

/// The daemon tells the app the profile's desktops and its current desktop.
pub(super) fn arrange(world: &mut World, current: &str, desktops: Vec<Desktop>) {
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: profile(current),
        desktops,
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
}

/// The daemon changes desktop 1, the current desktop and the only one.
fn becomes(world: &mut World, desktop: Desktop) {
    arrange(world, "work/desktop_1", vec![desktop]);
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

fn json(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

/// Each move the app sent as its leaf, anchor, edge and whether it took the whole column.
pub(super) fn moves(world: &World) -> Vec<(String, String, String, bool)> {
    sent(world, "desktop_move_leaf")
        .iter()
        .map(|r| {
            (
                r["leaf_id"].as_str().unwrap().to_owned(),
                r["anchor_id"].as_str().unwrap_or_default().to_owned(),
                r["edge"].as_str().unwrap().to_owned(),
                r["whole_column"] == true,
            )
        })
        .collect()
}

pub(super) fn moved(
    leaf: &str,
    anchor: &str,
    edge: &str,
    whole_column: bool,
) -> (String, String, String, bool) {
    (leaf.into(), anchor.into(), edge.into(), whole_column)
}

fn notice(world: &World) -> Option<String> {
    world
        .screen()
        .find(Target::key("notice.text"))
        .and_then(|n| n.name)
}

/// The agents the screen shows, left to right.
pub(super) fn screen(world: &World) -> Vec<String> {
    let mut shown: Vec<(f32, String)> = world
        .screen()
        .all(Target::role("group"))
        .into_iter()
        .filter_map(|n| n.name?.strip_prefix("Agent ").map(str::to_owned))
        .filter_map(|leaf| {
            let [x, ..] = world.runtime().presented(&format!("tile.{leaf}"))?.0;
            Some((x, leaf))
        })
        .collect();
    shown.sort_by(|a, b| a.0.total_cmp(&b.0));
    shown.dedup_by(|a, b| a.1 == b.1);
    shown.into_iter().map(|(_, leaf)| leaf).collect()
}

fn width(world: &World, leaf: &str) -> f32 {
    world
        .runtime()
        .presented(&format!("tile.{leaf}"))
        .unwrap_or_else(|| panic!("{leaf} is drawn"))
        .0[2]
}

fn keyboard(world: &mut World) -> Value {
    world
        .automate("state", serde_json::json!({"of": "window"}))
        .unwrap()["keyboard"]["pane"]
        .clone()
}

/// A point in `leaf`'s tile at fractions `fx`, `fy` of its width and height.
fn in_tile(world: &World, leaf: &str, fx: f32, fy: f32) -> (f32, f32) {
    at(world, &format!("tile.{leaf}"), fx, fy)
}

/// A point in the element `key` names at fractions `fx`, `fy` of its width and height.
pub(super) fn at(world: &World, key: &str, fx: f32, fy: f32) -> (f32, f32) {
    let [x, y, w, h] = world
        .runtime()
        .presented(key)
        .unwrap_or_else(|| panic!("{key} is drawn"))
        .0;
    (x + w * fx, y + h * fy)
}

pub(super) fn drag(world: &mut World, from: &str, to: (f32, f32)) {
    let from = from.to_owned();
    world.gesture(|app| app.drag(Target::key(from), to));
}

/// Drags `tile`'s header and drops it at `share` of the width of the entry or count `key`.
pub(super) fn drop_on(world: &mut World, tile: &str, key: &str, share: f32) {
    let to = at(world, key, share, 0.5);
    drag(world, &format!("tile.{tile}.header"), to);
}

fn divider_at(world: &World, split: &str) -> (f32, f32) {
    at(world, &format!("divider.{split}"), 0.5, 0.5)
}

fn drag_divider(world: &mut World, split: &str, by: f32) {
    let (x, y) = divider_at(world, split);
    world.gesture(|app| {
        app.drag_from((x, y), (x + by, y));
        app.release((x + by, y));
    });
}

/// The daemon answers the held move it made, after the arrangement it sent for it, as the
/// daemon does.
fn answer_move(world: &mut World) {
    let held = world.daemon.sent_of("desktop_move_leaf")[0].clone();
    let done = message(ProfileActionResultMessage {
        action: held["cmd"].as_str().unwrap().into(),
        request_id: held["request_id"].as_str().unwrap().into(),
        success: true,
        ..ProfileActionResultMessage::new()
    });
    world.daemon.reply_to(&held, done);
    world.settle();
}

/// The answer to a command the daemon refused with `error`.
pub(super) fn refused(r: &Request, error: &str) -> Value {
    message(ProfileActionResultMessage {
        action: r["cmd"].as_str().unwrap().into(),
        request_id: r["request_id"].as_str().unwrap().into(),
        success: false,
        error: Some(error.into()),
        ..ProfileActionResultMessage::new()
    })
}

fn rest(world: &mut World) {
    world.advance(Duration::from_secs(10));
    assert!(world.runtime_is_at_rest());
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
fn a_refused_drop_says_the_keys_typed_for_it_were_not_delivered_and_sends_none() {
    let mut world = start(TWO_FIT, None, vec![four("a")]);
    world
        .daemon
        .answer_in_turn("desktop_move_leaf", [Answer::Hold]);

    let to = in_tile(&world, "b", 0.97, 0.5);
    drag(&mut world, "shelf.entry.d", to);
    world.gesture(|app| app.type_text("y"));
    let drop = world.daemon.sent_of("desktop_move_leaf")[0].clone();
    world.daemon.reply_to(&drop, refused(&drop, "refused"));
    world.settle();

    let said = notice(&world).unwrap_or_default();
    assert!(
        said.contains("Input typed while switching could not be delivered"),
        "{said:?}"
    );
    assert!(typed(&world).is_empty(), "{:?}", typed(&world));
    rest(&mut world);
}

#[test]
fn a_stacks_divider_whose_tile_closes_mid_drag_lets_go_so_the_next_header_drag_moves_its_tile() {
    let stack = [below(pane("a"), pane("c")), pane("b")];
    let mut world = start(TWO_FIT, None, vec![tiles("a", stack)]);
    let (x, y) = divider_at(&world, "horizontal:a");
    world.gesture(|app| app.drag_from((x, y), (x, y + 100.0)));
    becomes(&mut world, tiles("a", panes(["a", "b"])));
    world.gesture(|app| app.release((x, y + 100.0)));

    let to = in_tile(&world, "b", 0.5, 0.97);
    drag(&mut world, "tile.a.header", to);

    assert_eq!(moves(&world).len(), 1, "{:?}", moves(&world));
    rest(&mut world);
}

#[test]
fn a_stack_entry_dropped_on_a_short_tiles_top_edge_stacks_at_the_band_the_pointer_chose() {
    for (name, y, share) in [
        ("at the edge, the narrowest band", 0.02, 0.15),
        ("between snaps, where the pointer is", 0.2, 0.2),
        ("near a quarter, a quarter", 0.24, 0.25),
    ] {
        let size = (TWO_FIT + BESIDE_TILES, 600.0 + ABOVE_TILES);
        let mut world = start_sized(
            size,
            None,
            vec![tiles(
                "a",
                [pane("a"), pane("b"), pane("c"), below(pane("d"), pane("e"))],
            )],
        );

        let to = in_tile(&world, "b", 0.5, y);
        drag(&mut world, "shelf.entry.d", to);

        assert_eq!(moves(&world), [moved("d", "b", "top", true)], "{name}");
        let sent_share = sent(&world, "desktop_move_leaf")[0]["leaf_share"]
            .as_f64()
            .unwrap();
        assert!(
            (sent_share - share).abs() < 1e-3,
            "{name}: {sent_share} is not {share}"
        );
        assert_eq!(notice(&world), None, "{name}");
        rest(&mut world);
    }
}

#[test]
fn a_refused_swap_keeps_the_slots_tile_and_sends_no_second_move() {
    let mut world = start(THREE_FIT, None, vec![four("a")]);
    world
        .daemon
        .on("desktop_move_leaf", |r| refused(r, "refused"));

    let to = at(&world, "tile.a", 0.5, 0.5);
    drag(&mut world, "shelf.entry.d", to);
    world.settle();

    assert_eq!(sent(&world, "desktop_move_leaf").len(), 1);
    assert_eq!(
        notice(&world).as_deref(),
        Some("Could not put that tile in the slot: refused")
    );
    assert_eq!(screen(&world), ["a", "b", "c"]);
    assert_eq!(
        keyboard(&mut world),
        "a",
        "the keyboard goes back to the slot's tile"
    );
    rest(&mut world);
}

fn in_sidebar(world: &World, slot: u32) -> (f32, f32) {
    at(
        world,
        &format!("sidebar.desktop.work/desktop_{slot}"),
        0.5,
        0.5,
    )
}

#[test]
fn an_entry_carried_to_another_desktop_by_resting_on_it_lands_beside_a_tile_without_replacing_it() {
    let mut world = start(TWO_FIT, None, vec![four("a"), other()]);
    world
        .daemon
        .answer_in_turn("desktop_move_leaf", [Answer::Hold]);

    let over = in_sidebar(&world, 2);
    world.gesture(|app| app.drag_over(Target::key("shelf.entry.d"), over));
    world.advance(Duration::from_millis(400));
    assert_eq!(
        sent(&world, "desktop_set_current"),
        [json(
            r#"{"profile_id":"work","desktop_id":"work/desktop_2"}"#
        )]
    );
    arrange(&mut world, "work/desktop_2", vec![four("a"), other()]);
    assert_eq!(screen(&world), ["x"]);

    let to = in_tile(&world, "x", 0.5, 0.5);
    world.gesture(|app| {
        app.move_to(to);
        app.release(to);
    });

    let sent_moves = sent(&world, "desktop_move_leaf");
    assert_eq!(sent_moves.len(), 1, "{sent_moves:?}");
    assert_eq!(sent_moves[0]["source_desktop_id"], "work/desktop_1");
    assert_eq!(sent_moves[0]["target_desktop_id"], "work/desktop_2");
    assert_eq!(sent_moves[0]["leaf_id"], "d");
    assert_eq!(sent_moves[0]["anchor_id"], "x");
    assert_eq!(sent_moves[0]["whole_column"], true);
    let landed = desktop(2, "d", row([pane("x"), pane("d")]));
    let left = tiles("a", panes(["a", "b", "c"]));
    arrange(&mut world, "work/desktop_2", vec![left, landed]);
    answer_move(&mut world);
    assert_eq!(
        keyboard(&mut world),
        "d",
        "the brought tile takes the keyboard"
    );
    rest(&mut world);
}

#[test]
fn a_refused_shelf_drop_gives_the_tile_back_and_names_the_failure() {
    let mut world = start(THREE_FIT, None, vec![four("a")]);
    world
        .daemon
        .on("desktop_move_leaf", |r| refused(r, "refused"));
    assert_eq!(screen(&world), ["a", "b", "c"]);

    drop_on(&mut world, "c", "shelf.entry.d", 0.25);
    world.settle();

    assert_eq!(
        notice(&world).as_deref(),
        Some("Could not move that tile: refused")
    );
    becomes(&mut world, four("c"));
    assert_eq!(
        screen(&world),
        ["a", "b", "c"],
        "the refused drop does not show its pair once the tile becomes active"
    );
    rest(&mut world);
}

#[test]
fn a_refused_width_goes_back_and_names_the_failure() {
    let mut world = start(TWO_FIT, None, vec![four("a")]);
    world
        .daemon
        .on("desktop_set_wanted_cols", |r| refused(r, "refused"));
    let before = width(&world, "a");

    drag_divider(&mut world, "row:a", 50.0);
    world.settle();

    assert_eq!(
        notice(&world).as_deref(),
        Some("Could not save that width: refused")
    );
    rest(&mut world);
    assert_eq!(width(&world, "a"), before);
}
