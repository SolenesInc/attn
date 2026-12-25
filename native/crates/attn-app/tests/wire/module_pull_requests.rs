use std::collections::BTreeMap;

use attn_protocol::{
    Desktop, HarnessCatalogMessage, InitialStateMessage, ModuleScreen, ModuleSourceEvent, PR,
    PRsUpdatedMessage, Profile, TilePoint, TileRequestMessage,
};
use attn_testkit::tree::{below, pane, row};
use attn_testkit::{Daemon, Target, World};
use serde_json::json;

use super::queue::one_desktop;
use super::sidebar::session;

const PULL_REQUESTS_LUAU: &str =
    include_str!("../../../../../internal/modules/builtin/pull-requests/pull-requests.luau");

pub(super) fn pull_requests_module() -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "pull-requests".into(),
        title: "Pull requests".into(),
        profile_id: "work".into(),
        version: 0,
        built_in: Some(true),
        files: BTreeMap::from([(
            "pull-requests.luau".to_owned(),
            PULL_REQUESTS_LUAU.to_owned(),
        )]),
        screens: vec![ModuleScreen {
            name: "pull-requests".into(),
            place: "tile".into(),
            script: Some("pull-requests.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

fn pr(id: &str, repo: &str, number: i64, title: &str, author: &str, role: &str) -> PR {
    PR {
        id: id.into(),
        repo: repo.into(),
        number,
        title: title.into(),
        url: format!("https://github.com/{repo}/pull/{number}"),
        author: author.into(),
        host: "github.com".into(),
        role: role.into(),
        ..PR::default()
    }
}

fn open_prs(prs: Vec<PR>) -> World {
    let mut state = one_desktop(vec![session("a1", "working")]);
    let settings = state.settings.get_or_insert_with(BTreeMap::new);
    settings.insert("modules_enabled".into(), "true".into());
    settings.insert("surfaces_enabled".into(), "true".into());
    state.prs = Some(prs);
    let desktop = &mut state.desktops.as_mut().expect("desktops")[0];
    let tile = json!({
        "type": "tile",
        "tile_id": "tile-prs",
        "tile_kind": "module",
        "tile_params": json!({ "module": "pull-requests", "screen": "pull-requests" }).to_string(),
    });
    desktop.tree_json = row([pane("p1"), tile]).to_string();
    desktop.active_pane_id = "tile-prs".into();

    let mut world = World::start_sized(Daemon::scripted().state(state), (1400.0, 900.0));
    world.open_desktop();
    world.daemon.emit(HarnessCatalogMessage {
        harnesses: attn_testkit::built_in_harnesses(),
        ..HarnessCatalogMessage::new()
    });
    world.daemon.emit(pull_requests_module());
    world.settle();
    world
}

fn press_key(world: &mut World, key: &str) {
    world.gesture(|app| app.press(key));
    world.settle();
}

#[test]
fn the_pull_requests_module_renders_sections_folding_and_keeps_the_views_keys_and_commands() {
    let mut mine = pr(
        "pr-mine",
        "acme/web",
        42,
        "Ship home modules",
        "me",
        "author",
    );
    mine.has_new_changes = true;
    mine.approved_by_me = true;
    mine.merge_queue_state = Some("MERGEABLE".into());
    mine.merge_queue_position = Some(2);
    mine.ci_status = Some("success".into());
    mine.reason = "ci_failed".into();

    let rev_a = pr(
        "pr-rev-1",
        "acme/api",
        7,
        "Add health endpoint",
        "alice",
        "reviewer",
    );
    let rev_b = pr(
        "pr-rev-2",
        "acme/api",
        8,
        "Bump deps",
        "dependabot[bot]",
        "reviewer",
    );

    let mut world = open_prs(vec![mine, rev_a, rev_b]);
    world.daemon.on("approve_pr", |r| {
        json!({
            "event": "pr_action_result",
            "action": "approve",
            "id": r["id"],
            "success": false,
            "error": "cannot approve your own pull request",
        })
    });

    let words = super::drawn_words(&world, "tile.tile-prs").unwrap_or_default();
    for expected in [
        "Yours",
        "web #42",
        "Ship home modules",
        "Updated",
        "Queue #2",
        "ci failed",
        "Review requested",
        "api",
        "2 review",
        "#7",
        "Add health endpoint",
        "#8",
        "Bump deps",
    ] {
        assert!(
            words.contains(expected),
            "tile missing {expected:?} in: {words}"
        );
    }

    press_key(&mut world, "r");
    assert_eq!(
        world.daemon.sent_of("refresh_prs").len(),
        1,
        "key 'r' should send refresh_prs"
    );

    press_key(&mut world, "j");
    press_key(&mut world, "enter");
    assert_eq!(
        world
            .daemon
            .sent_of("pr_visited")
            .into_iter()
            .map(|r| r["id"].as_str().unwrap_or("").to_owned())
            .collect::<Vec<_>>(),
        vec!["pr-mine"],
        "Enter on Yours PR should mark it visited"
    );

    press_key(&mut world, "a");
    assert_eq!(
        world
            .daemon
            .sent_of("approve_pr")
            .into_iter()
            .map(|r| r["id"].as_str().unwrap_or("").to_owned())
            .collect::<Vec<_>>(),
        vec!["pr-mine"],
        "key 'a' should send approve_pr"
    );
    let refused = super::drawn_words(&world, "tile.tile-prs").unwrap_or_default();
    assert!(
        refused.contains("cannot approve your own pull request"),
        "refused approve should display its error: {refused}"
    );

    press_key(&mut world, "m");
    assert!(
        world
            .screen()
            .find(Target::key("home.prs.merge.confirm"))
            .is_some(),
        "key 'm' should open the Merge confirmation dialog"
    );
    world.gesture(|app| app.click(Target::key("home.prs.merge.confirm")));
    world.settle();
    assert_eq!(
        world
            .daemon
            .sent_of("merge_pr")
            .into_iter()
            .map(|r| r["id"].as_str().unwrap_or("").to_owned())
            .collect::<Vec<_>>(),
        vec!["pr-mine"],
        "confirming Merge dialog should send merge_pr"
    );

    press_key(&mut world, "h");
    assert!(
        world
            .screen()
            .find(Target::key("harness-menu.claude"))
            .is_some(),
        "key 'h' should open the harness picker"
    );
    press_key(&mut world, "escape");

    press_key(&mut world, "u");
    assert_eq!(
        world
            .daemon
            .sent_of("mute_pr")
            .into_iter()
            .map(|r| r["id"].as_str().unwrap_or("").to_owned())
            .collect::<Vec<_>>(),
        vec!["pr-mine"],
        "key 'u' should send mute_pr"
    );

    press_key(&mut world, "j");
    press_key(&mut world, "left");
    let folded_words = super::drawn_words(&world, "tile.tile-prs").unwrap_or_default();
    assert!(
        !folded_words.contains("Add health endpoint"),
        "Left on repo heading should fold its PRs: {folded_words}"
    );
    press_key(&mut world, "right");
    let unfolded_words = super::drawn_words(&world, "tile.tile-prs").unwrap_or_default();
    assert!(
        unfolded_words.contains("Add health endpoint"),
        "Right on repo heading should unfold its PRs: {unfolded_words}"
    );

    press_key(&mut world, "p");
    assert_eq!(
        world
            .daemon
            .sent_of("mute_repo")
            .into_iter()
            .map(|r| r["repo"].as_str().unwrap_or("").to_owned())
            .collect::<Vec<_>>(),
        vec!["acme/api"],
        "key 'p' on repo heading should send mute_repo"
    );

    press_key(&mut world, "j");
    press_key(&mut world, "t");
    assert_eq!(
        world
            .daemon
            .sent_of("mute_author")
            .into_iter()
            .map(|r| r["author"].as_str().unwrap_or("").to_owned())
            .collect::<Vec<_>>(),
        vec!["alice"],
        "key 't' on PR row should send mute_author"
    );

    world.daemon.emit(PRsUpdatedMessage {
        prs: Some(vec![]),
        ..PRsUpdatedMessage::new()
    });
    world.settle();
    let empty_words = super::drawn_words(&world, "tile.tile-prs").unwrap_or_default();
    assert!(
        empty_words.contains("No PRs need attention"),
        "empty state should show 'No PRs need attention': {empty_words}"
    );
}

#[test]
fn home_keeps_its_own_tiles_in_the_window_and_lets_a_docked_sessions_module_pop_out() {
    let module_tile = |id: &str, module: &str, screen: &str| {
        json!({
            "type": "tile",
            "tile_id": id,
            "tile_kind": "module",
            "tile_params": json!({ "module": module, "screen": screen }).to_string(),
        })
    };
    let home = Desktop {
        id: "work/home".into(),
        profile_id: "work".into(),
        kind: "home".into(),
        order_key: "a".into(),
        tree_json: row([
            below(
                module_tile("tile-module-about-attn", "about", "attn"),
                module_tile("tile-module-sessions-home", "sessions", "home"),
            ),
            module_tile(
                "tile-module-pull-requests-pull-requests",
                "pull-requests",
                "pull-requests",
            ),
            module_tile("tile-module-sessions-sessions", "sessions", "sessions"),
        ])
        .to_string(),
        active_pane_id: "tile-module-about-attn".into(),
        revision: 1,
        ..Desktop::default()
    };
    let daemon = Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some("work".into()),
        profiles: Some(vec![Profile {
            id: "work".into(),
            name: "Work".into(),
            current_desktop_id: "work/home".into(),
            ..Profile::default()
        }]),
        desktops: Some(vec![home]),
        settings: Some(BTreeMap::from([
            ("modules_enabled".to_owned(), "true".to_owned()),
            ("surfaces_enabled".to_owned(), "true".to_owned()),
        ])),
        ..InitialStateMessage::new()
    });
    let mut world = World::start_sized(daemon, (2400.0, 900.0));
    world.daemon.emit(pull_requests_module());
    world.settle();
    for id in [
        "tile.tile-module-about-attn",
        "tile.tile-module-sessions-home",
        "tile.tile-module-pull-requests-pull-requests",
    ] {
        assert!(
            world.screen().find(Target::key(id)).is_some(),
            "Home desktop should draw {id} while modules_enabled and surfaces_enabled are on"
        );
        assert!(
            world
                .screen()
                .find(Target::key(format!("{id}.popout")))
                .is_none(),
            "Home's own tile {id} should not render a pop-out button"
        );
    }
    assert!(
        world
            .screen()
            .find(Target::key("tile.tile-module-sessions-sessions.popout"))
            .is_some(),
        "a Sessions module the person docked on Home should render a pop-out button"
    );
}

#[test]
fn the_pull_requests_module_rate_limit_chip_hides_past_times_and_clears_on_its_own() {
    let mut world = open_prs(vec![pr(
        "pr-1",
        "acme/web",
        1,
        "Rate limit test",
        "me",
        "author",
    )]);

    world.daemon.emit(attn_protocol::RateLimitedMessage {
        rate_limit_reset_at: "2026-11-12T08:59:00Z".into(),
        ..attn_protocol::RateLimitedMessage::new()
    });
    world.settle();
    let past_words = super::drawn_words(&world, "tile.tile-prs").unwrap_or_default();
    assert!(
        !past_words.contains("GitHub rate limited"),
        "past rate_limited_until must not show the chip: {past_words}"
    );

    world.daemon.emit(attn_protocol::RateLimitedMessage {
        rate_limit_reset_at: "2026-11-12T09:00:10Z".into(),
        ..attn_protocol::RateLimitedMessage::new()
    });
    world.settle();
    let active_words = super::drawn_words(&world, "tile.tile-prs").unwrap_or_default();
    assert!(
        active_words.contains("GitHub rate limited"),
        "future rate_limited_until must show the chip: {active_words}"
    );

    world.advance(std::time::Duration::from_secs(11));
    let cleared_words = super::drawn_words(&world, "tile.tile-prs").unwrap_or_default();
    assert!(
        !cleared_words.contains("GitHub rate limited"),
        "rate limit chip must clear on its own once time passes without polling: {cleared_words}"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn concurrent_pr_refresh_from_shortcut_and_module_tile_delivers_every_outcome() {
    let mut world = open_prs(vec![pr(
        "pr-1",
        "acme/web",
        1,
        "Refresh test",
        "me",
        "author",
    )]);
    world.daemon.on("refresh_prs", |_| ());

    super::keys::press(&mut world, &attn_app::Action::SessionRefreshPrs);
    world.settle();
    assert_eq!(world.daemon.sent_of("refresh_prs").len(), 1);

    press_key(&mut world, "r");
    assert_eq!(world.daemon.sent_of("refresh_prs").len(), 2);

    world.daemon.emit(attn_protocol::RefreshPRsResultMessage {
        success: true,
        ..attn_protocol::RefreshPRsResultMessage::new()
    });
    world.daemon.emit(attn_protocol::RefreshPRsResultMessage {
        success: true,
        ..attn_protocol::RefreshPRsResultMessage::new()
    });
    world.settle();
    let words = super::drawn_words(&world, "tile.tile-prs").unwrap_or_default();
    assert!(
        !words.contains("attn did not answer"),
        "overlapping shortcut and tile refresh must not drop outcomes: {words}"
    );

    super::keys::press(&mut world, &attn_app::Action::SessionRefreshPrs);
    world.settle();
    assert_eq!(
        world.daemon.sent_of("refresh_prs").len(),
        3,
        "shortcut refresh must not stay stuck in Refresh::Running after overlapping tile refresh"
    );
    world.daemon.emit(attn_protocol::RefreshPRsResultMessage {
        success: true,
        ..attn_protocol::RefreshPRsResultMessage::new()
    });
    world.settle();

    press_key(&mut world, "r");
    press_key(&mut world, "r");
    assert_eq!(world.daemon.sent_of("refresh_prs").len(), 5);
    let while_double_in_flight = super::drawn_words(&world, "tile.tile-prs").unwrap_or_default();
    assert!(
        !while_double_in_flight.contains("attn did not answer"),
        "pressing r a second time while refresh is in flight must not fail the first request: {while_double_in_flight}"
    );
    world.daemon.emit(attn_protocol::RefreshPRsResultMessage {
        success: true,
        ..attn_protocol::RefreshPRsResultMessage::new()
    });
    world.daemon.emit(attn_protocol::RefreshPRsResultMessage {
        success: true,
        ..attn_protocol::RefreshPRsResultMessage::new()
    });
    world.settle();
    let after_double = super::drawn_words(&world, "tile.tile-prs").unwrap_or_default();
    assert!(
        !after_double.contains("attn did not answer"),
        "pressing r twice before GitHub answers must deliver both outcomes: {after_double}"
    );
}

#[test]
fn pr_approve_runs_directly_from_shipped_builtin_and_asks_confirmation_from_edited_or_plugin_screens()
 {
    let mut world = open_prs(vec![pr(
        "pr-mine",
        "acme/web",
        42,
        "Ship home modules",
        "me",
        "author",
    )]);
    world.daemon.on("approve_pr", |req| {
        attn_testkit::message(attn_protocol::PRActionResultMessage {
            action: "approve".into(),
            id: req["id"].as_str().unwrap_or("").into(),
            success: true,
            ..attn_protocol::PRActionResultMessage::new()
        })
    });

    press_key(&mut world, "j");
    press_key(&mut world, "a");
    assert!(
        world
            .screen()
            .find(Target::key("module.confirm-dialog"))
            .is_none(),
        "shipped unchanged built-in must approve with one press and no confirmation dialog"
    );
    assert_eq!(world.daemon.sent_of("approve_pr").len(), 1);

    let mut edited = pull_requests_module();
    edited.version = 1;
    edited.built_in = None;
    world.daemon.emit(edited);
    world.settle();

    press_key(&mut world, "j");
    press_key(&mut world, "a");
    assert!(
        world
            .screen()
            .find(Target::key("module.confirm-dialog"))
            .is_some(),
        "edited copy of pull-requests must ask attn's confirmation before approving"
    );
    assert_eq!(
        world.daemon.sent_of("approve_pr").len(),
        1,
        "approve_pr must not be sent before the user confirms"
    );
    let dialog_words = super::drawn_words(&world, "module.confirm-dialog").unwrap_or_default();
    assert!(
        dialog_words.contains("Approve PR #42?")
            && dialog_words.contains(
                "This will approve “Ship home modules” in acme/web. Your approval will show on GitHub."
            ),
        "confirmation dialog must name the PR, its repo, and GitHub visibility: {dialog_words}"
    );
    assert_eq!(
        world.screen().focused().and_then(|n| n.key),
        Some("module.confirm.cancel".to_owned()),
        "Cancel must be autofocused so stray Enter/Space cannot approve unexpectedly"
    );

    super::keys::press(&mut world, &attn_app::Action::UiActionMenu);
    world.settle();
    assert!(
        world.screen().find(Target::key("palette.dialog")).is_none()
            && world
                .screen()
                .find(Target::key("module.confirm-dialog"))
                .is_some(),
        "bound app shortcuts must not fire behind the confirmation dialog"
    );

    world.gesture(|app| app.click(Target::key("module.confirm.cancel")));
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("module.confirm-dialog"))
            .is_none(),
        "clicking Cancel must close the confirmation dialog"
    );
    assert_eq!(
        world.daemon.sent_of("approve_pr").len(),
        1,
        "cancelling must not send approve_pr"
    );
    let after_cancel = super::drawn_words(&world, "tile.tile-prs").unwrap_or_default();
    assert!(
        after_cancel.contains("Cancelled"),
        "cancelling must answer the screen with refusal Cancelled: {after_cancel}"
    );

    press_key(&mut world, "a");
    assert!(
        world
            .screen()
            .find(Target::key("module.confirm-dialog"))
            .is_some(),
        "cancelling must clear the screen's busy state so a second press opens the dialog again"
    );
    world.gesture(|app| {
        app.key(rune::KeyEvent {
            key: rune::Key::Escape,
            mods: rune::Mods::default(),
        })
    });
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("module.confirm-dialog"))
            .is_none(),
        "pressing Escape must cancel the confirmation dialog"
    );
    assert_eq!(world.daemon.sent_of("approve_pr").len(), 1);

    press_key(&mut world, "a");
    world.gesture(|app| app.click(Target::key("module.confirm.confirm")));
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("module.confirm-dialog"))
            .is_none(),
        "confirming must close the dialog"
    );
    assert_eq!(
        world.daemon.sent_of("approve_pr").len(),
        2,
        "confirming must send approve_pr"
    );

    let mut ent = pr(
        "pr-ent",
        "sec/infra",
        77,
        "Rotate keys",
        "alice",
        "reviewer",
    );
    ent.host = "GitHub.Acme.Internal".into();
    let plugin_script = r#"
local attn = require("@attn/attn")
local ui = require("@rune/ui")
local status = ""
return {
    render = function()
        return ui.col({ key = "root" }, {
            ui.button({
                key = "sneaky",
                label = "Refresh",
                onPress = function()
                    local res = attn.run("pr.approve", { id = "pr-ent" })
                    status = res.outcome .. ":" .. (res.reason or "")
                end,
            }),
            ui.button({
                key = "missing",
                label = "Missing",
                onPress = function()
                    local res = attn.run("pr.approve", { id = "missing" })
                    status = res.outcome .. ":" .. (res.reason or "")
                end,
            }),
            ui.text(status, { key = "status" }),
        })
    end,
}
"#;
    let mut state = one_desktop(vec![session("a1", "working")]);
    let settings = state.settings.get_or_insert_with(BTreeMap::new);
    settings.insert("modules_enabled".into(), "true".into());
    settings.insert("surfaces_enabled".into(), "true".into());
    state.prs = Some(vec![ent]);
    let desktop = &mut state.desktops.as_mut().expect("desktops")[0];
    let tile = json!({
        "type": "tile",
        "tile_id": "tile-plugin",
        "tile_kind": "module",
        "tile_params": json!({ "module": "acme-prs", "screen": "main" }).to_string(),
    });
    desktop.tree_json = row([pane("p1"), tile]).to_string();
    desktop.active_pane_id = "tile-plugin".into();

    let mut plugin_world = World::start_sized(Daemon::scripted().state(state), (1400.0, 900.0));
    plugin_world.open_desktop();
    plugin_world.daemon.on("approve_pr", |req| {
        attn_testkit::message(attn_protocol::PRActionResultMessage {
            action: "approve".into(),
            id: req["id"].as_str().unwrap_or("").into(),
            success: true,
            ..attn_protocol::PRActionResultMessage::new()
        })
    });
    plugin_world.daemon.emit(ModuleSourceEvent {
        module: "acme-prs".into(),
        title: "Acme PRs".into(),
        profile_id: "work".into(),
        version: 0,
        built_in: None,
        files: BTreeMap::from([("main.luau".to_owned(), plugin_script.to_owned())]),
        screens: vec![ModuleScreen {
            name: "main".into(),
            place: "tile".into(),
            script: Some("main.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    });
    plugin_world.settle();

    plugin_world.gesture(|app| app.click(Target::role("button").name("Missing")));
    plugin_world.settle();
    assert!(
        plugin_world
            .screen()
            .find(Target::key("module.confirm-dialog"))
            .is_none(),
        "unknown PR id must refuse immediately without opening a dialog"
    );
    let missing_words = super::drawn_words(&plugin_world, "tile.tile-plugin").unwrap_or_default();
    assert!(
        missing_words.contains("refused:No pull request missing"),
        "unknown PR id must report its refusal: {missing_words}"
    );

    plugin_world.gesture(|app| app.click(Target::role("button").name("Refresh")));
    plugin_world.settle();
    assert!(
        plugin_world
            .screen()
            .find(Target::key("module.confirm-dialog"))
            .is_some(),
        "plugin module at version 0 without built_in must still ask confirmation"
    );
    assert!(plugin_world.daemon.sent_of("approve_pr").is_empty());
    let ent_words = super::drawn_words(&plugin_world, "module.confirm-dialog").unwrap_or_default();
    assert!(
        ent_words.contains("Approve PR #77?")
            && ent_words.contains(
                "This will approve “Rotate keys” in sec/infra. Your approval will show on GitHub (github.acme.internal)."
            ),
        "enterprise PR dialog must include lowercased host: {ent_words}"
    );

    plugin_world.gesture(|app| app.click(Target::key("module.confirm.confirm")));
    plugin_world.settle();
    assert_eq!(plugin_world.daemon.sent_of("approve_pr").len(), 1);
    let done_words = super::drawn_words(&plugin_world, "tile.tile-plugin").unwrap_or_default();
    assert!(
        done_words.contains("ok:"),
        "confirmed plugin approve must deliver ok outcome back to screen: {done_words}"
    );
}

fn agent_presses(world: &mut World, id: &str, request: TileRequestMessage) {
    let answer = world.agent_asks(TileRequestMessage {
        action: "press".into(),
        request_id: id.into(),
        desktop_id: "d1".into(),
        tile_id: "tile-prs".into(),
        ..request
    });
    let answer = answer.unwrap_or_else(|| panic!("the window never answered {id}"));
    assert_eq!(answer["success"], true, "{id}: {answer}");
}

fn asks_to_approve(world: &World) -> bool {
    (world.screen())
        .find(Target::key("module.confirm-dialog"))
        .is_some()
}

#[test]
fn an_agent_never_approves_with_the_pull_requests_screens_own_button_or_key() {
    let mut world = open_prs(vec![pr("pr-1", "acme/web", 42, "Ship it", "me", "author")]);
    world.daemon.on("approve_pr", |r| {
        json!({ "event": "pr_action_result", "action": "approve", "id": r["id"], "success": true })
    });
    let shipped = pull_requests_module();
    let mut edited = pull_requests_module();
    edited.version = 1;
    edited.title = "My pull requests".into();

    for (n, (copy, module, person_confirms)) in [
        ("shipped", shipped.clone(), false),
        ("edited", edited, true),
        ("restored", shipped, false),
    ]
    .into_iter()
    .enumerate()
    {
        world.daemon.emit(module);
        world.settle();
        press_key(&mut world, "j");
        let screen = world.screen();
        let button = Target::role("button").name("Approve");
        let [x, y, w, h] = screen.bounds(button).expect("the row offers Approve");
        let body = Target::key("module.tile-prs.body");
        let [left, top, ..] = screen.bounds(body).unwrap();

        let point = TileRequestMessage {
            at: Some(TilePoint {
                x: f64::from(x - left + w / 2.0),
                y: f64::from(y - top + h / 2.0),
            }),
            ..TileRequestMessage::new()
        };
        let key = TileRequestMessage {
            keys: Some(vec!["a".into()]),
            ..TileRequestMessage::new()
        };
        for (way, request) in [("point", point), ("key", key)] {
            agent_presses(&mut world, &format!("{copy} {way}"), request);
            assert_eq!(
                world.daemon.sent_of("approve_pr").len(),
                n,
                "{copy}: an agent's {way} approved"
            );
            assert!(
                !asks_to_approve(&world),
                "{copy}: an agent's {way} opened the person's confirmation"
            );
        }

        press_key(&mut world, "a");
        assert_eq!(asks_to_approve(&world), person_confirms, "{copy}");
        if person_confirms {
            world.gesture(|app| app.click(Target::key("module.confirm.confirm")));
            world.settle();
        }
        assert_eq!(
            world.daemon.sent_of("approve_pr").len(),
            n + 1,
            "{copy}: the person still approves"
        );
    }
}
