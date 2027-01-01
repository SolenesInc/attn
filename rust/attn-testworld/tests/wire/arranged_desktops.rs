use attn_protocol::{
    CrewStartResult, Desktop, DesktopCreateMessage, DesktopDockTileMessage, DesktopRenameResult,
    LayoutDockEdge, ProfileActionResultMessage, ProfileArrangementChangedMessage, ProfileRef,
    SeedPlantResult, TileListResult, TileListing, TileMoveResult,
};
use attn_testworld::{App, CLAUDE, CODEX, Client, World};
use serde::Serialize;
use serde_json::{Value, json};

fn act(app: &App, command: &impl Serialize, request: &str) -> ProfileActionResultMessage {
    let answers = |told: &ProfileActionResultMessage| told.request_id == request;
    let told = app.request(command, "profile_action_result", answers);
    assert!(told.success, "{request}: {:?}", told.error);
    told
}

fn go_to_new_desktop(app: &App, slot: i64) -> String {
    let request = format!("open {slot}");
    let create = DesktopCreateMessage {
        profile_id: ProfileRef::new(app.selected_profile()),
        request_id: request.clone(),
        shortcut_slot: Some(slot),
        ..DesktopCreateMessage::default()
    };
    let made = act(app, &create, &request).profile.unwrap();
    made.current_desktop_id
}

fn dock_seed(app: &App, desktop: &str, tile: &str, seed: &str) {
    let request = format!("dock {tile} on {desktop}");
    let dock = DesktopDockTileMessage {
        desktop_id: desktop.into(),
        edge: LayoutDockEdge::Right,
        tile_id: tile.into(),
        tile_kind: "seed".into(),
        tile_params: Some(seed.into()),
        request_id: request.clone(),
        ..DesktopDockTileMessage::new()
    };
    act(app, &dock, &request);
}

fn listed(cli: &Client, asks: &str) -> Vec<TileListing> {
    let listed: TileListResult = cli.run_in(asks, "tile ls", json!({}));
    listed.tiles
}

fn arranged(app: &App, holds: impl Fn(&[Desktop]) -> bool) -> ProfileArrangementChangedMessage {
    let changed = |m: &ProfileArrangementChangedMessage| holds(&m.desktops);
    app.await_event("profile_arrangement_changed", changed)
}

fn shows(desktops: &[Desktop], desktop: &str, session: &str) -> bool {
    let mut on = desktops.iter().filter(|shown| shown.id == desktop);
    on.any(|shown| shown.panes.iter().any(|p| p.session_id.as_str() == session))
}

fn refused(cli: &Client, asks: &str, command: &str, args: Value, code: &str, says: &str) {
    let refusal = cli.refusal_as(asks, command, args.clone());
    assert!(
        refusal.code == code && refusal.message.contains(says) && refusal.fix.is_some(),
        "{command} {args}: {refusal:?}, want {code} saying {says:?} and what to do"
    );
}

#[test]
fn a_chat_moves_itself_and_the_chief_moves_it_while_the_user_stays_where_they_are() {
    let mut w = World::new(&[CLAUDE, CODEX]);
    let (app, cli) = (w.app(), w.client());
    app.leave_home();
    let chat = w.codex_chat(&app);
    let (first, _) = app.pane(&chat).expect("the chat in a tile");
    let other = w.codex_chat(&app);
    let (_, in_view) = app.pane(&other).expect("the other chat in a tile");

    let moved: TileMoveResult = cli.run_in(&chat, "tile move", json!({"desktop": "8"}));
    assert_eq!(moved.from_desktop_id.as_deref(), Some(&*first), "{moved:?}");
    assert_eq!(moved.desktop_created, Some(true), "{moved:?}");
    let told = arranged(&app, |on| shows(on, &moved.desktop_id, &chat));
    assert_eq!(told.profile.current_desktop_id, first);
    let seen = told.desktops.iter().find(|d| d.id == first).unwrap();
    assert_eq!(seen.active_pane_id, in_view);

    let take = json!({"tile": chat, "desktop": "1"});
    let outside = "delegation-chain rule";
    refused(
        &cli,
        &other,
        "tile move",
        take.clone(),
        "not_allowed",
        outside,
    );
    let start = json!({"member": "chief", "agent": CLAUDE});
    let chief: CrewStartResult = cli.run("crew start", start);
    let back: TileMoveResult = cli.run_in(chief.session_id.as_str(), "tile move", take.clone());
    assert_eq!(back.desktop_id, first);
    let on = w.app().initial.desktops.clone().unwrap();
    assert!(shows(&on, &first, &chat), "{on:?}");
    let seen = on.iter().find(|desktop| desktop.id == first).unwrap();
    assert_eq!(seen.active_pane_id, in_view, "a tile arrived in view");
    let again: TileMoveResult = cli.run_in(chief.session_id.as_str(), "tile move", take);
    assert_eq!(again.unchanged, Some(true), "{again:?}");
}

#[test]
fn a_seed_tile_moves_from_the_desktop_of_the_agent_that_asks_and_from_no_other() {
    let mut w = World::new(&[CODEX]);
    let (app, cli) = (w.app(), w.client());
    app.leave_home();
    let chat = w.codex_chat(&app);
    let (here, _) = app.pane(&chat).expect("the chat in a tile");
    let plant = json!({"title": "Fix the flaky checkout test"});
    let seed: SeedPlantResult = cli.run_in(&chat, "seed plant", plant);
    let there = go_to_new_desktop(&app, 3);
    for desktop in [&here, &there] {
        dock_seed(&app, desktop, "tile-seed", &seed.id);
    }

    let theirs = json!({"tile": format!("{there}/tile-seed"), "desktop": here});
    refused(&cli, &chat, "tile move", theirs, "not_allowed", "Desktop 3");

    let mine = json!({"tile": format!("{here}/tile-seed"), "desktop": "3"});
    let moved: TileMoveResult = cli.run_in(&chat, "tile move", mine);
    let tiles = listed(&cli, &chat);
    let seeds: Vec<_> = tiles.iter().filter(|tile| tile.kind == "seed").collect();
    assert_eq!(seeds.len(), 2, "{tiles:?}");
    for tile in &seeds {
        assert_eq!(tile.desktop_id, there, "{tile:?}");
        assert_eq!(tile.title, "Fix the flaky checkout test", "{tile:?}");
    }
    assert!(
        seeds.iter().any(|tile| tile.tile == moved.tile) && moved.tile != "tile-seed",
        "{moved:?} names none of {seeds:?} alone"
    );
}

#[test]
fn an_agent_names_its_own_desktop_and_takes_the_name_away_and_home_keeps_its_name() {
    let mut w = World::new(&[CLAUDE, CODEX]);
    let (app, cli) = (w.app(), w.client());
    app.leave_home();
    let chat = w.codex_chat(&app);
    let (own, _) = app.pane(&chat).expect("the chat in a tile");
    let empty = go_to_new_desktop(&app, 3);

    let name = json!({"desktop": "1", "name": "Billing"});
    let named: DesktopRenameResult = cli.run_in(&chat, "desktop rename", name);
    assert_eq!((&*named.desktop, &named.desktop_id), ("Billing", &own));
    arranged(&app, |on| {
        on.iter().any(|d| d.id == own && d.name == "Billing")
    });
    let shown = listed(&cli, &chat);
    assert!(
        shown
            .iter()
            .any(|tile| tile.desktop_id == own && tile.desktop == "Billing"),
        "{shown:?}"
    );
    let clear = json!({"desktop": "billing", "clear": true});
    let cleared: DesktopRenameResult = cli.run_in(&chat, "desktop rename", clear);
    assert_eq!(cleared.desktop, "Desktop 1");

    let theirs = json!({"desktop": "3", "name": "Billing"});
    refused(
        &cli,
        &chat,
        "desktop rename",
        theirs.clone(),
        "not_allowed",
        "Desktop 3",
    );
    let start = json!({"member": "chief", "agent": CLAUDE});
    let chief: CrewStartResult = cli.run("crew start", start);
    let chief = chief.session_id.as_str();
    let named: DesktopRenameResult = cli.run_in(chief, "desktop rename", theirs);
    assert_eq!(named.desktop_id, empty);
    let home = cli.refusal_as(
        chief,
        "desktop rename",
        json!({"desktop": "Home", "name": "Office"}),
    );
    assert!(home.message.contains("Home cannot be renamed"), "{home:?}");
    let neither = cli.refusal_as(&chat, "desktop rename", json!({"desktop": "1"}));
    assert_eq!(neither.code, "usage", "{neither:?}");
}
