use std::collections::BTreeMap;

use attn_app::{Action, BuiltInView};
use attn_protocol::{
    Desktop, DesktopTileContentMessage, InitialStateMessage, PR, SeedContinuation, Session,
    ViewDocument, ViewSource, ViewValues,
};
use attn_testkit::tree::{below, pane, row, tile};
use attn_testkit::{Target, World};
use serde_json::{Value, json};

use super::palette::chord;
use super::queue::{ago, changes, plain, sent_ids, turn};
use super::sidebar::session;

const DESKTOP: &str = "d1";

fn tile_id(view: BuiltInView) -> String {
    format!("tile-{}", view.name())
}

fn view_tile(view: BuiltInView) -> Value {
    let mut tile = tile(&tile_id(view), "markdown");
    tile["tile_params"] = view.params().into();
    tile
}

/// A terminal above attn, beside Sessions above Pull requests: two columns, which an ordinary
/// desktop's screen shows together.
fn beside_a_terminal() -> Value {
    row([
        below(pane("p0"), view_tile(BuiltInView::Attn)),
        below(
            view_tile(BuiltInView::Sessions),
            view_tile(BuiltInView::PullRequests),
        ),
    ])
}

fn desktop(tree: Value) -> Desktop {
    Desktop {
        id: DESKTOP.into(),
        profile_id: "work".into(),
        name: "Desktop 1".into(),
        shortcut_slot: Some(1),
        order_key: "a".into(),
        tree_json: tree.to_string(),
        active_pane_id: "p0".into(),
        panes: vec![super::sidebar::pane(DESKTOP, "p0", "busy")],
        revision: 1,
        ..Desktop::default()
    }
}

fn state(tree: Value, sessions: Vec<Session>, settings: &[(&str, &str)]) -> InitialStateMessage {
    let mut state = super::sidebar::state(sessions, vec![desktop(tree)]);
    state.settings = Some(
        settings
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect::<BTreeMap<_, _>>(),
    );
    state.prs = Some(vec![PR {
        id: "p1".into(),
        number: 1,
        role: "reviewer".into(),
        title: "review this".into(),
        repo: "victorarias/attn".into(),
        author: "someone".into(),
        reason: "review_requested".into(),
        url: "https://github.com/victorarias/attn/pull/1".into(),
        host: "github.com".into(),
        state: "waiting".into(),
        ..PR::default()
    }]);
    state
}

const VIEWS_AND_QUEUE: [(&str, &str); 2] =
    [("views_enabled", "true"), ("queue_mode_enabled", "true")];

fn start(mut state: InitialStateMessage) -> World {
    let settings = state.settings.replace(BTreeMap::new());
    let daemon = super::palette::daemon(state, vec![]);
    daemon.on("approve_pr", |r| {
        attn_testkit::message(attn_protocol::PRActionResultMessage {
            action: "approve".into(),
            id: r["id"].as_str().unwrap().into(),
            success: true,
            ..attn_protocol::PRActionResultMessage::new()
        })
    });
    let mut world = World::start_sized_with_prefs(daemon, (1600.0, 900.0), seen_the_tour());
    world.open_desktop();
    world.daemon.emit(attn_protocol::SettingsUpdatedMessage {
        settings,
        ..attn_protocol::SettingsUpdatedMessage::new()
    });
    world.settle();
    world
}

/// Prefs in which this release's tour was seen, so it does not cover the desktop, and its
/// banner still shows.
fn seen_the_tour() -> rune::prefs::Prefs {
    let mut prefs = rune::prefs::Prefs::memory();
    prefs
        .set(
            attn_app::whats_new::SEEN_PREF,
            &attn_app::whats_new::RELEASE.to_owned(),
        )
        .expect("memory prefs keep every value");
    prefs
}

fn checked(world: &World, key: &str) -> bool {
    world
        .screen()
        .get(Target::key(key))
        .states
        .iter()
        .any(|s| s == "checked")
}

fn focused(world: &World) -> Option<String> {
    world.screen().focused().and_then(|n| n.key)
}

fn tab_to(world: &mut World, key: &str) {
    for _ in 0..200 {
        if focused(world).as_deref() == Some(key) {
            return;
        }
        world.gesture(|app| app.key(plain(rune::Key::Tab)));
    }
    panic!(
        "Tab never reached {key}; focus ended on {:?}",
        focused(world)
    );
}

const SESSIONS: &str =
    include_str!("../../../../../internal/viewlang/testdata/v1/views/sessions.json");
const PULL_REQUESTS: &str =
    include_str!("../../../../../internal/viewlang/testdata/v1/views/pull-requests.json");
const ATTN: &str = include_str!("../../../../../internal/viewlang/testdata/v1/views/attn.json");

/// The view `view` as the home sends it to its tile: its shipped file checked, with the values
/// of its data set.
fn shows(world: &mut World, view: BuiltInView, values: Value) {
    let checked = match view {
        BuiltInView::Attn => ATTN,
        BuiltInView::Sessions => SESSIONS,
        BuiltInView::PullRequests => PULL_REQUESTS,
    };
    let checked: Value = serde_json::from_str(checked).unwrap();
    let document = ViewDocument {
        language: 1,
        parts: serde_json::from_value(checked["parts"].clone()).unwrap(),
        sources: vec![ViewSource {
            id: view.name().into(),
            kind: "attn".into(),
            data: true,
            state: "ok".into(),
            ..ViewSource::default()
        }],
        values: vec![ViewValues {
            source: view.name().into(),
            kind: "attn".into(),
            values,
        }],
        ..ViewDocument::default()
    };
    world.daemon.emit(DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: tile_id(view),
        tile_kind: "markdown".into(),
        path: format!("/views/work/{}/view.md", view.name()),
        view: Some(document),
        ..DesktopTileContentMessage::new()
    });
    world.settle();
}

fn sessions() -> Value {
    json!({
        "commands": ["new-session", "follow"],
        "asks": [],
        "turns": [{"id": "busy", "name": "busy", "state": "waiting_input", "commands": ["open"]}],
        "groups": [],
        "snoozed": [{"id": "nap", "name": "nap", "state": "idle", "commands": ["open", "unsnooze"]}],
    })
}

fn pull_requests() -> Value {
    let pr = |id: &str, number: i64, commands: &[&str]| json!({"id": id, "number": number, "title": format!("pull request {number}"), "repo": "victorarias/attn", "ci": "success", "approved_mark": "✓", "commands": commands});
    json!({
        "commands": ["refresh"],
        "yours": [pr("p1", 1, &["open", "approve", "merge", "mute"])],
        "review": [{"id": "victorarias/attn", "name": "attn", "count": 1, "commands": ["mute-repo"],
            "rows": [pr("p2", 2, &["open", "approve", "mute"])]}],
    })
}

fn app() -> Value {
    json!({"commands": ["settings"], "name": "attn", "tagline": "attention hub",
        "whats_new": [{"id": "new-look", "line": "New in attn", "commands": ["whats-new", "dismiss-whats-new"]}]})
}

fn all_three(world: &mut World) {
    shows(world, BuiltInView::Attn, app());
    shows(world, BuiltInView::Sessions, sessions());
    shows(world, BuiltInView::PullRequests, pull_requests());
}

/// The keys of the controls named `name` in the tile that shows `view`.
fn controls(world: &World, view: BuiltInView, name: &str) -> Vec<String> {
    world
        .screen()
        .descendants(Target::key(format!("tile.{}", tile_id(view))))
        .into_iter()
        .filter(|n| n.name.as_deref() == Some(name))
        .filter(|n| matches!(n.role.as_str(), "button" | "check-box"))
        .filter_map(|n| n.key)
        .collect()
}

fn the_control(world: &World, view: BuiltInView, name: &str) -> String {
    let keys = controls(world, view, name);
    assert_eq!(
        keys.len(),
        1,
        "{name} controls in the {view:?} tile: {keys:?}\n{}",
        world.screen()
    );
    keys[0].clone()
}

fn press(world: &mut World, view: BuiltInView, name: &str) {
    let key = the_control(world, view, name);
    world.gesture(|app| app.click(Target::key(key)));
    world.settle();
}

const FOLLOW: &str = "Take me to the next agent that needs you";

fn runs(world: &World) -> Vec<(Value, Value)> {
    (world.daemon.sent_of("view_run").iter())
        .map(|r| (r["command"].clone(), r["rows"].clone()))
        .collect()
}

#[test]
fn each_view_draws_its_shipped_file_in_its_tile_from_the_homes_values() {
    let mut world = start(state(
        beside_a_terminal(),
        vec![session("busy", "working")],
        &VIEWS_AND_QUEUE,
    ));
    all_three(&mut world);

    for (view, title, said) in [
        (BuiltInView::Attn, "attn", "attention hub"),
        (BuiltInView::Sessions, "Sessions", "nap"),
        (
            BuiltInView::PullRequests,
            "Pull requests",
            "#2 pull request 2",
        ),
    ] {
        let frame = world
            .screen()
            .get(Target::key(format!("tile.{}", tile_id(view))));
        assert_eq!(
            frame.name.as_deref(),
            Some(title),
            "the {view:?} tile's name"
        );
        assert!(
            (world
                .screen()
                .descendants(Target::key(format!("tile.{}", tile_id(view))))
                .iter())
            .any(|n| n.name.as_deref() == Some(said) || n.value.as_deref() == Some(said)),
            "the {view:?} tile does not say {said:?}:\n{}",
            world.screen()
        );
    }
    assert_eq!(
        controls(&world, BuiltInView::PullRequests, "Merge").len(),
        1,
        "merge shows only on the row whose commands list it"
    );
    assert!(controls(&world, BuiltInView::Sessions, "Unsnooze").len() == 1);
    assert!(
        (world.screen())
            .descendants(Target::key(format!("tile.{}", tile_id(BuiltInView::Attn))))
            .iter()
            .any(|n| n.role == "image"
                && n.name.as_deref() == Some("attn")
                && n.key.as_deref().unwrap_or_default().ends_with(".mark")),
        "the attn view draws its logo beside its name:\n{}",
        world.screen()
    );
    let marks: Vec<_> = (world.screen())
        .descendants(Target::key(format!(
            "tile.{}",
            tile_id(BuiltInView::PullRequests)
        )))
        .into_iter()
        .filter_map(|n| n.name)
        .filter(|name| name == "success" || name == "✓")
        .collect();
    assert_eq!(
        marks,
        ["✓", "success", "✓", "success"],
        "each pull request's approval and CI draw as marks:\n{}",
        world.screen()
    );
    assert!(
        world.runtime_rests_for(std::time::Duration::from_secs(59)),
        "the desktop with the three views draws nothing until the minute Sessions' ages move on"
    );
}

#[test]
fn attns_commands_run_from_the_views_controls() {
    let mut world = start(state(
        beside_a_terminal(),
        vec![session("busy", "working")],
        &VIEWS_AND_QUEUE,
    ));
    world.daemon.on(
        "view_run",
        |r| json!({"event": "view_run_result", "request_id": r["request_id"], "success": true}),
    );
    all_three(&mut world);

    let approve = controls(&world, BuiltInView::PullRequests, "Approve");
    world.gesture(|app| app.click(Target::key(approve[0].clone())));
    world.settle();
    press(&mut world, BuiltInView::Sessions, "Unsnooze");
    assert_eq!(
        runs(&world),
        [
            (json!("approve"), json!(["p1"])),
            (json!("unsnooze"), json!(["nap"]))
        ]
    );

    press(&mut world, BuiltInView::PullRequests, "Merge");
    assert!(
        world
            .screen()
            .find(Target::role("dialog").name("Merge PR #1?"))
            .is_some(),
        "no question \"Merge PR #1?\" over the window:\n{}",
        world.screen()
    );
    world.gesture(|app| app.click(Target::key("view.confirm.yes")));
    world.settle();
    assert_eq!(runs(&world).last(), Some(&(json!("merge"), json!(["p1"]))));

    let follow = the_control(&world, BuiltInView::Sessions, FOLLOW);
    world.gesture(|app| app.click(Target::key(follow.clone())));
    assert!(checked(&world, &follow));

    press(&mut world, BuiltInView::Attn, "Settings");
    assert!(
        world
            .screen()
            .find(Target::role("dialog").name("Settings"))
            .is_some()
    );
    assert_eq!(
        runs(&world).len(),
        3,
        "the app runs follow and settings itself"
    );
    world.gesture(|app| app.key(plain(rune::Key::Escape)));
    world.settle();

    press(&mut world, BuiltInView::Attn, "What's new");
    assert!(
        world
            .screen()
            .find(Target::key("whats-new.primary"))
            .is_some(),
        "no tour over the window:\n{}",
        world.screen()
    );
    world.gesture(|app| app.key(plain(rune::Key::Escape)));
    world.settle();
    press(&mut world, BuiltInView::Attn, "Dismiss what's new");
    assert_eq!(
        runs(&world).last(),
        Some(&(json!("dismiss-whats-new"), json!(["new-look"])))
    );
}

#[test]
fn tab_reaches_a_views_controls_in_its_tile_and_space_presses_them() {
    let mut world = start(state(
        beside_a_terminal(),
        vec![session("busy", "working")],
        &VIEWS_AND_QUEUE,
    ));
    world.daemon.on(
        "view_run",
        |r| json!({"event": "view_run_result", "request_id": r["request_id"], "success": true}),
    );
    all_three(&mut world);

    let follow = the_control(&world, BuiltInView::Sessions, FOLLOW);
    tab_to(&mut world, &follow);
    world.gesture(|app| app.key(plain(rune::Key::Text(" ".into()))));
    assert!(checked(&world, &follow));

    let unsnooze = the_control(&world, BuiltInView::Sessions, "Unsnooze");
    tab_to(&mut world, &unsnooze);
    world.gesture(|app| app.key(plain(rune::Key::Text(" ".into()))));
    assert_eq!(runs(&world), [(json!("unsnooze"), json!(["nap"]))]);
}

#[test]
fn following_from_a_desktop_that_shows_sessions_opens_the_next_turn() {
    let mut state = state(
        beside_a_terminal(),
        vec![session("busy", "working"), session("other", "working")],
        &VIEWS_AND_QUEUE,
    );
    state.desktops.as_mut().unwrap().push(Desktop {
        id: "d2".into(),
        order_key: "b".into(),
        shortcut_slot: Some(2),
        tree_json: pane("p1").to_string(),
        active_pane_id: "p1".into(),
        panes: vec![super::sidebar::pane("d2", "p1", "other")],
        ..desktop(pane("p1"))
    });
    let mut world = start(state);
    shows(&mut world, BuiltInView::Sessions, sessions());
    let follow = the_control(&world, BuiltInView::Sessions, FOLLOW);

    changes(&mut world, turn("other", 0));
    assert_eq!(
        sent_ids(&world, "desktop_show_session"),
        Vec::<String>::new(),
        "nothing follows before the user asks"
    );

    changes(&mut world, session("other", "working"));
    world.gesture(|app| app.click(Target::key(follow.clone())));
    changes(&mut world, turn("other", 0));
    assert_eq!(sent_ids(&world, "desktop_show_session"), ["other"]);
}

#[test]
fn a_controls_letter_runs_nothing_where_the_view_does_not_offer_its_command() {
    let mut world = start(state(
        beside_a_terminal(),
        vec![session("busy", "working")],
        &VIEWS_AND_QUEUE,
    ));
    shows(&mut world, BuiltInView::Sessions, sessions());
    run_palette_command(&mut world, "Show Sessions in a tile");
    let follow = the_control(&world, BuiltInView::Sessions, FOLLOW);
    world.gesture(|app| app.type_text("o"));
    assert!(
        checked(&world, &follow),
        "o runs follow where the view offers it; focus is on {:?}",
        focused(&world)
    );
    world.gesture(|app| app.type_text("o"));
    assert!(!checked(&world, &follow));

    let mut not_offered = sessions();
    not_offered["commands"] = json!(["new-session"]);
    shows(&mut world, BuiltInView::Sessions, not_offered);
    assert!(controls(&world, BuiltInView::Sessions, FOLLOW).is_empty());
    world.gesture(|app| app.type_text("o"));
    shows(&mut world, BuiltInView::Sessions, sessions());
    let follow = the_control(&world, BuiltInView::Sessions, FOLLOW);
    assert!(
        !checked(&world, &follow),
        "o switched follow on while the view offered no follow switch"
    );
}

#[test]
fn a_view_tile_stays_in_its_desktop() {
    let mut state = state(
        beside_a_terminal(),
        vec![session("busy", "working")],
        &VIEWS_AND_QUEUE,
    );
    state.desktops.as_mut().unwrap()[0].active_pane_id = tile_id(BuiltInView::Sessions);
    let mut world = start(state);

    for view in BuiltInView::ALL {
        assert!(
            world
                .screen()
                .find(Target::key(format!("tile.{}.popout", tile_id(view))))
                .is_none(),
            "the {view:?} tile offers no pop-out"
        );
    }
    let ev = chord(Action::TilePopOut);
    world.gesture(|app| app.key(ev));
    assert_eq!(world.daemon.sent_of("desktop_pop_out_leaf").len(), 0);
}

fn run_palette_command(world: &mut World, text: &str) {
    let ev = chord(Action::UiCommandPalette);
    world.gesture(|app| app.key(ev));
    world.gesture(|app| app.type_text(text));
    world.gesture(|app| app.key(plain(rune::Key::Enter)));
}

#[test]
fn the_palette_puts_a_view_on_the_current_desktop_and_goes_to_it_once_there() {
    let mut world = start(state(
        row([pane("p0")]),
        vec![session("busy", "working")],
        &VIEWS_AND_QUEUE,
    ));
    world.daemon.on("desktop_dock_tile", |r| {
        serde_json::json!({"event": "profile_action_result", "action": r["cmd"], "request_id": r["request_id"], "success": true})
    });

    run_palette_command(&mut world, "Show Pull requests in a tile");
    let docks = world.daemon.sent_of("desktop_dock_tile");
    assert_eq!(docks.len(), 1);
    assert_eq!(docks[0]["desktop_id"], DESKTOP);
    assert_eq!(docks[0]["tile_kind"], "markdown");
    assert_eq!(
        BuiltInView::named_by(docks[0]["tile_params"].as_str().unwrap()),
        Some(BuiltInView::PullRequests)
    );

    let profile = super::sidebar::state(vec![], vec![desktop(row([pane("p0")]))])
        .profiles
        .unwrap()
        .remove(0);
    world
        .daemon
        .emit(attn_protocol::ProfileArrangementChangedMessage {
            profile,
            desktops: vec![Desktop {
                revision: 2,
                ..desktop(row([pane("p0"), view_tile(BuiltInView::PullRequests)]))
            }],
            ..attn_protocol::ProfileArrangementChangedMessage::new()
        });
    world.settle();
    run_palette_command(&mut world, "Show Pull requests in a tile");
    assert_eq!(
        world.daemon.sent_of("desktop_dock_tile").len(),
        1,
        "a view the desktop shows is gone to, not docked again"
    );
}

#[test]
fn the_palette_offers_no_view_while_views_are_off() {
    let mut world = start(state(
        row([pane("p0")]),
        vec![session("busy", "working")],
        &[],
    ));
    let ev = chord(Action::UiCommandPalette);
    world.gesture(|app| app.key(ev));
    world.gesture(|app| app.type_text("in a tile"));

    let titles = super::palette::titles(&world);
    assert!(
        !titles.iter().any(|t| t.starts_with("Show Sessions")),
        "views off, yet the palette offers {titles:?}"
    );
}

#[test]
fn a_kept_views_tile_is_named_by_the_view_then_by_its_heading() {
    let mut kept = tile("tile-view-needs-me", "markdown");
    kept["tile_params"] = serde_json::json!({ "view": "needs-me" }).to_string().into();
    let mut world = start(state(
        row([pane("p0"), kept]),
        vec![session("busy", "working")],
        &VIEWS_AND_QUEUE,
    ));
    let name = |world: &World| {
        world
            .screen()
            .get(Target::key("tile.tile-view-needs-me"))
            .name
            .clone()
    };
    assert_eq!(
        name(&world).as_deref(),
        Some("needs-me"),
        "the tile's name before its view arrives"
    );

    world.daemon.emit(attn_protocol::DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: "tile-view-needs-me".into(),
        tile_kind: "markdown".into(),
        path: "/data/views/work/needs-me/view.md".into(),
        content: "<!-- attn-view 1 -->\n# Needs me\n".into(),
        view: Some(attn_protocol::ViewDocument {
            language: 1,
            ..attn_protocol::ViewDocument::default()
        }),
        ..attn_protocol::DesktopTileContentMessage::new()
    });
    world.settle();
    assert_eq!(
        name(&world).as_deref(),
        Some("Needs me"),
        "the tile's name once its view arrives"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_kept_view_goes_by_view_in_the_sidebar_as_attn_s_own_views_do() {
    let mut kept = tile("tile-view-todo", "markdown");
    kept["tile_params"] = serde_json::json!({ "view": "todo" }).to_string().into();
    let world = start(state(
        row([pane("p0"), below(view_tile(BuiltInView::Sessions), kept)]),
        vec![session("busy", "working")],
        &[("views_enabled", "true")],
    ));
    let words: Vec<_> = [tile_id(BuiltInView::Sessions), "tile-view-todo".to_owned()]
        .iter()
        .map(|tile| {
            world
                .screen()
                .get(Target::key(format!("sidebar.tile.{DESKTOP}.{tile}.kind")))
                .name
                .unwrap_or_default()
        })
        .collect();
    assert_eq!(words, ["VIEW", "VIEW"]);
}

/// The row of the list in the tile that shows `view` whose title says `title`.
fn the_row(world: &World, view: BuiltInView, title: &str) -> String {
    let rows: Vec<_> = (world.screen())
        .descendants(Target::key(format!("tile.{}", tile_id(view))))
        .into_iter()
        .filter(|n| n.name.as_deref() == Some(title))
        .filter_map(|n| n.key)
        .filter(|key| {
            key.rsplit('.')
                .next()
                .is_some_and(|i| i.parse::<usize>().is_ok())
        })
        .filter(|key| key.contains(".row."))
        .collect();
    assert_eq!(
        rows.len(),
        1,
        "{title} rows in the {view:?} tile: {rows:?}\n{}",
        world.screen()
    );
    rows[0].clone()
}

/// What opening a row of each kind did: the agents shown, the ask the Asks sheet opened on,
/// and the links opened.
fn opened(world: &mut World) -> (Vec<String>, Option<String>, Vec<String>) {
    let screen = world.screen();
    let ask = (screen
        .find(Target::key("asks.list"))
        .map(|_| screen.descendants(Target::key("asks.list"))))
    .unwrap_or_default()
    .into_iter()
    .filter(|n| n.value.as_deref() == Some("current"))
    .find_map(|n| n.key?.strip_prefix("asks.row.").map(str::to_owned));
    (
        sent_ids(world, "desktop_show_session"),
        ask,
        world.opened_links(),
    )
}

fn with_an_ask() -> Value {
    let mut values = sessions();
    values["asks"] =
        json!([{"id": "a-release", "from": "web", "subject": "Release day", "commands": ["open"]}]);
    values
}

const PR_URL: &str = "https://github.com/victorarias/attn/pull/2";

fn pull_requests_with_urls() -> Value {
    let mut values = pull_requests();
    values["review"][0]["rows"][0]["url"] = PR_URL.into();
    values["yours"][0]["url"] = "https://github.com/victorarias/attn/pull/1".into();
    values
}

fn rows_shown() -> World {
    let mut world = start(state(
        beside_a_terminal(),
        vec![session("busy", "working"), session("nap", "idle")],
        &VIEWS_AND_QUEUE,
    ));
    world.daemon.on(
        "view_run",
        |r| json!({"event": "view_run_result", "request_id": r["request_id"], "success": true}),
    );
    super::asks::update_asks(
        &mut world,
        vec![super::asks::cache_store(), super::asks::release_day()],
    );
    shows(&mut world, BuiltInView::Attn, app());
    shows(&mut world, BuiltInView::Sessions, with_an_ask());
    shows(
        &mut world,
        BuiltInView::PullRequests,
        pull_requests_with_urls(),
    );
    world
}

fn none() -> (Vec<String>, Option<String>, Vec<String>) {
    (vec![], None, vec![])
}

/// Puts the view's highlight on `row` with j, from the tile the palette went to.
fn highlight(world: &mut World, view: BuiltInView, row: &str) {
    let document = format!("tile.{}.document", tile_id(view));
    let on = |world: &World| world.screen().get(Target::key(&document)).active_descendant;
    for _ in 0..40 {
        if on(world).as_deref() == Some(row) {
            return;
        }
        world.gesture(|app| app.type_text("j"));
        world.settle();
    }
    panic!("j never reached {row}; the highlight is on {:?}", on(world));
}

#[test]
fn a_click_on_a_row_opens_what_the_row_is_as_enter_on_it_does() {
    for (view, palette, title, wanted) in [
        (
            BuiltInView::Sessions,
            "Show Sessions in a tile",
            "busy",
            (vec!["busy".to_owned()], None, vec![]),
        ),
        (
            BuiltInView::Sessions,
            "Show Sessions in a tile",
            "web: Release day",
            (vec![], Some("a-release".to_owned()), vec![]),
        ),
        (
            BuiltInView::PullRequests,
            "Show Pull requests in a tile",
            "#2 pull request 2",
            (vec![], None, vec![PR_URL.to_owned()]),
        ),
    ] {
        let mut world = rows_shown();
        let row = the_row(&world, view, title);
        world.gesture(|app| app.click(Target::key(row.clone())));
        world.settle();
        assert_eq!(opened(&mut world), wanted, "a click on {row} ({title})");
        assert!(
            runs(&world).is_empty(),
            "open runs in the app, not at the home"
        );

        let mut world = rows_shown();
        run_palette_command(&mut world, palette);
        highlight(&mut world, view, &row);
        world.gesture(|app| app.key(plain(rune::Key::Enter)));
        world.settle();
        assert_eq!(opened(&mut world), wanted, "Enter on {row} ({title})");
    }
}

#[test]
fn a_rows_control_runs_its_own_command_and_a_row_that_cannot_open_takes_no_click() {
    let mut world = rows_shown();
    press(&mut world, BuiltInView::Sessions, "Unsnooze");
    assert_eq!(runs(&world), [(json!("unsnooze"), json!(["nap"]))]);
    assert_eq!(opened(&mut world), none(), "the control opened its row");

    let mut values = with_an_ask();
    values["turns"][0]["commands"] = json!([]);
    shows(&mut world, BuiltInView::Sessions, values);
    let row = the_row(&world, BuiltInView::Sessions, "busy");
    assert!(
        (world.screen().get(Target::key(&row)).states.iter()).any(|s| s == "disabled"),
        "a row whose commands lack open takes a click:\n{}",
        world.screen()
    );
    world.gesture(|app| app.click(Target::key(row)));
    world.settle();
    assert_eq!(opened(&mut world), none());
}

fn waiting() -> Value {
    let wait = |id: &str, tender: &str, next: &str, said: &str, mark: &str, commands: &[&str]| {
        json!({"id": id, "slug": id, "seed": "Ship the release", "tender": tender, "next": next,
            "deadline": ago(-180), "mark": mark, "said": said, "commands": commands})
    };
    let mut values = sessions();
    values["waits"] = json!([
        wait(
            "s-open",
            "web",
            "Merge once green",
            "s-open Ship the release · rings its open session",
            "waiting",
            &["open", "wake-now", "cancel-wait"]
        ),
        wait(
            "s-closed",
            "api",
            "Land after review",
            "s-closed Ship the release · resumes its closed session",
            "waiting",
            &["open", "wake-now", "cancel-wait"]
        ),
        wait(
            "s-risk",
            "docs",
            "Publish the guide",
            "s-risk Ship the release · wake at risk: the original directory no longer exists",
            "failure",
            &["open", "wake-now", "cancel-wait"]
        ),
        wait(
            "s-blocked",
            "ops",
            "Rotate the keys",
            "s-blocked Ship the release · resume blocked: the conversation is gone",
            "failure",
            &["open", "resume-here", "hand-over", "cancel-wait"]
        ),
    ]);
    values["ended_waits"] = json!([{"id": "s-done", "slug": "s-done", "seed": "Tidy up", "tender": "api",
        "next": "Check the rollout", "ended_at": ago(120), "cause": "deadline", "mark": "✓",
        "said": "Reached its deadline · woke api", "commands": ["open"]}]);
    values
}

fn waits_shown() -> World {
    let mut world = start(state(
        beside_a_terminal(),
        vec![session("busy", "working")],
        &VIEWS_AND_QUEUE,
    ));
    world.daemon.on(
        "view_run",
        |r| json!({"event": "view_run_result", "request_id": r["request_id"], "success": true}),
    );
    shows(&mut world, BuiltInView::Sessions, waiting());
    world
}

/// What the row of the Waiting or Ended waits list whose title says `title` draws, as its
/// parts name themselves, and its controls by name.
fn wait_row(world: &World, title: &str) -> (Vec<String>, Vec<String>) {
    let row = the_row(world, BuiltInView::Sessions, title);
    let parts = world.screen().descendants(Target::key(&row));
    let said = (parts.iter())
        .filter(|n| n.role != "button")
        .filter_map(|n| n.name.clone())
        .collect();
    let controls = (parts.iter())
        .filter(|n| n.role == "button")
        .filter_map(|n| n.name.clone())
        .collect();
    (said, controls)
}

fn the_wait_control(world: &World, title: &str, name: &str) -> String {
    let row = the_row(world, BuiltInView::Sessions, title);
    (world.screen().descendants(Target::key(&row)).into_iter())
        .find(|n| n.role == "button" && n.name.as_deref() == Some(name))
        .and_then(|n| n.key)
        .unwrap_or_else(|| panic!("no {name} on the row {title}:\n{}", world.screen()))
}

#[test]
fn the_waiting_section_lists_who_waits_for_what_until_when_how_it_wakes_and_the_waits_that_ended() {
    let mut world = waits_shown();
    for (title, mark, said, controls) in [
        (
            "web: Merge once green",
            "waiting",
            "s-open Ship the release · rings its open session",
            &["Wake now", "Cancel"][..],
        ),
        (
            "api: Land after review",
            "waiting",
            "s-closed Ship the release · resumes its closed session",
            &["Wake now", "Cancel"][..],
        ),
        (
            "docs: Publish the guide",
            "failure",
            "s-risk Ship the release · wake at risk: the original directory no longer exists",
            &["Wake now", "Cancel"][..],
        ),
        (
            "ops: Rotate the keys",
            "failure",
            "s-blocked Ship the release · resume blocked: the conversation is gone",
            &["Resume here", "Hand over", "Cancel"][..],
        ),
    ] {
        let (shown, offered) = wait_row(&world, title);
        for part in [mark, said, "in 3h"] {
            assert!(
                shown.iter().any(|s| s == part),
                "the Waiting row {title} does not say {part:?}: {shown:?}"
            );
        }
        assert_eq!(offered, controls, "the controls of the Waiting row {title}");
    }
    let (shown, offered) = wait_row(&world, "api: Check the rollout");
    for part in ["✓", "Reached its deadline · woke api", "2h ago"] {
        assert!(
            shown.iter().any(|s| s == part),
            "the ended row does not say {part:?}: {shown:?}"
        );
    }
    assert!(offered.is_empty(), "an ended wait offers {offered:?}");
    assert!(
        world.runtime_rests_for(std::time::Duration::from_secs(59)),
        "the Waiting section draws nothing until the minute its countdowns move on"
    );

    shows(&mut world, BuiltInView::Sessions, sessions());
    for heading in ["Waiting", "Ended waits"] {
        assert!(
            (world.screen())
                .find(Target::role("heading").name(heading))
                .is_none(),
            "Sessions shows {heading} with no waits:\n{}",
            world.screen()
        );
    }
}

#[test]
fn wake_now_and_cancel_on_a_waiting_row_send_their_commands_for_that_seed() {
    let mut world = waits_shown();
    let wake = the_wait_control(&world, "api: Land after review", "Wake now");
    world.gesture(|app| app.click(Target::key(wake)));
    world.settle();
    assert_eq!(runs(&world), [(json!("wake-now"), json!(["s-closed"]))]);

    let cancel = the_wait_control(&world, "docs: Publish the guide", "Cancel");
    world.gesture(|app| app.click(Target::key(cancel)));
    world.settle();
    assert!(
        (world.screen())
            .find(
                Target::role("dialog").name("Cancel the wait on s-risk? Nothing wakes docs then.")
            )
            .is_some(),
        "Cancel asks nothing first:\n{}",
        world.screen()
    );
    assert_eq!(runs(&world).len(), 1, "Cancel ran before the user said yes");
    world.gesture(|app| app.click(Target::key("view.confirm.yes")));
    world.settle();
    assert_eq!(
        runs(&world).last(),
        Some(&(json!("cancel-wait"), json!(["s-risk"])))
    );
}

#[test]
fn a_wait_whose_resume_is_blocked_resumes_here_or_opens_its_seed_with_the_handover_drafted() {
    let mut blocked = super::garden::seed("s-blocked", "Ship the release");
    blocked.status = "growing".into();
    blocked.continuation = Some(SeedContinuation {
        agent: "claude".into(),
        cwd: "/work/attn".into(),
        handover_placement: "reuse_cwd".into(),
        ..SeedContinuation::default()
    });
    let mut shown = state(
        beside_a_terminal(),
        vec![session("busy", "working")],
        &VIEWS_AND_QUEUE,
    );
    shown.seeds = Some(vec![blocked.clone()]);
    let mut world = start(shown);
    world.daemon.on(
        "view_run",
        |r| json!({"event": "view_run_result", "request_id": r["request_id"], "success": true}),
    );
    let mut values = waiting();
    values["waits"] = json!([values["waits"][3].clone()]);
    shows(&mut world, BuiltInView::Sessions, values);
    world.daemon.on(
        "seed_resume",
        |r| json!({"event": "seed_resume_result", "request_id": r["request_id"], "success": true}),
    );
    let held = blocked.clone();
    world.daemon.on("seed_document_get", move |r| {
        super::garden::document_reply(r, Some(held.clone()))
    });

    let resume = the_wait_control(&world, "ops: Rotate the keys", "Resume here");
    world.gesture(|app| app.click(Target::key(resume)));
    world.settle();
    let resumed: Vec<Value> = (world.daemon.sent_of("seed_resume").iter())
        .map(|r| r["seed_id"].clone())
        .collect();
    assert_eq!(resumed, [json!("s-blocked")]);
    assert!(runs(&world).is_empty(), "Resume here runs in the app");

    let hand_over = the_wait_control(&world, "ops: Rotate the keys", "Hand over");
    world.gesture(|app| app.click(Target::key(hand_over)));
    world.settle();
    let asked: Vec<Value> = (world.daemon.sent_of("seed_document_get").iter())
        .map(|r| r["seed_id"].clone())
        .collect();
    assert!(
        asked.contains(&json!("s-blocked")),
        "Hand over read {asked:?}"
    );
    assert!(
        (world.screen())
            .find(Target::key("garden.handover.form"))
            .is_some(),
        "Hand over did not open the seed's handover:\n{}",
        world.screen()
    );
    assert_eq!(
        (world.screen())
            .get(Target::key("garden.handover.cwd"))
            .value
            .as_deref(),
        Some("/work/attn"),
        "the handover is drafted from the seed's last agent"
    );
}

#[test]
fn a_group_controls_letter_runs_from_its_heading_by_keyboard() {
    let mut world = start(state(
        beside_a_terminal(),
        vec![session("busy", "working")],
        &VIEWS_AND_QUEUE,
    ));
    world.daemon.on(
        "view_run",
        |r| json!({"event": "view_run_result", "request_id": r["request_id"], "success": true}),
    );
    shows(&mut world, BuiltInView::PullRequests, pull_requests());
    run_palette_command(&mut world, "Show Pull requests in a tile");

    let mute_key = the_control(&world, BuiltInView::PullRequests, "Mute repo");
    let help = world
        .screen()
        .get(Target::key(mute_key))
        .description
        .unwrap_or_default();
    let letter = help
        .split_whitespace()
        .last()
        .filter(|s| s.len() == 1)
        .expect("Mute repo shows its shortcut letter in its tooltip")
        .to_ascii_lowercase();

    // First stop is the first PR row in Yours; j moves to the Review group heading.
    world.gesture(|app| app.type_text("j"));
    world.settle();
    world.gesture(|app| app.type_text(&letter));
    world.settle();

    assert_eq!(
        runs(&world),
        [(json!("mute-repo"), json!(["victorarias/attn"]))],
        "pressing {letter} on the group heading did not run mute-repo"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn pull_requests_h_opens_choose_harness_anchored_to_the_row_and_does_not_collide_with_refresh() {
    let mut initial = state(
        beside_a_terminal(),
        vec![session("busy", "working")],
        &VIEWS_AND_QUEUE,
    );
    initial.prs = Some(vec![attn_protocol::PR {
        id: "gh:2".into(),
        number: 2,
        title: "pull request 2".into(),
        repo: "victorarias/attn".into(),
        url: PR_URL.into(),
        head_branch: Some("fix-2".into()),
        ..attn_protocol::PR::default()
    }]);
    let mut world = start(initial);
    world.daemon.emit(attn_protocol::HarnessCatalogMessage {
        harnesses: vec![
            attn_protocol::Harness {
                id: "claude".into(),
                name: "Claude Code".into(),
                offered: true,
                installation: "installed".into(),
                ..attn_protocol::Harness::default()
            },
            attn_protocol::Harness {
                id: "codex".into(),
                name: "Codex".into(),
                offered: true,
                installation: "installed".into(),
                ..attn_protocol::Harness::default()
            },
        ],
        ..attn_protocol::HarnessCatalogMessage::new()
    });
    world.settle();
    world.daemon.on(
        "view_run",
        |r| json!({"event": "view_run_result", "request_id": r["request_id"], "success": true}),
    );
    let mut values = pull_requests_with_urls();
    values["review"][0]["rows"][0]["id"] = "gh:2".into();
    values["review"][0]["rows"][0]["commands"] =
        json!(["open", "new-session", "choose-harness", "mute"]);
    shows(&mut world, BuiltInView::PullRequests, values);

    run_palette_command(&mut world, "Show Pull requests in a tile");
    let row = the_row(&world, BuiltInView::PullRequests, "#2 pull request 2");
    highlight(&mut world, BuiltInView::PullRequests, &row);
    let row_rect = world.rect(&row);

    world.gesture(|app| app.type_text("h"));
    world.settle();
    assert!(
        runs(&world).is_empty(),
        "h collided with refresh instead of opening choose-harness: {:?}",
        runs(&world)
    );
    let menu = world.rect("harness-menu.claude");
    assert!(
        menu[0] > 0.0 || menu[1] > 0.0,
        "harness-menu anchored to empty string at {menu:?} instead of row {row_rect:?}"
    );
    assert!(
        (menu[1] - (row_rect[1] + row_rect[3])).abs() < 200.0
            || (menu[1] + menu[3] - row_rect[1]).abs() < 200.0,
        "harness-menu {menu:?} is not anchored near row {row_rect:?}"
    );

    world.gesture(|app| app.key(plain(rune::Key::Escape)));
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("harness-menu.claude"))
            .is_none(),
        "Escape closes harness-menu"
    );

    world.gesture(|app| app.type_text("H"));
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("harness-menu.claude"))
            .is_some(),
        "uppercase H also opens choose-harness"
    );
    world.gesture(|app| app.key(plain(rune::Key::Escape)));
    world.settle();
    assert!(world.runtime_is_at_rest());
}
