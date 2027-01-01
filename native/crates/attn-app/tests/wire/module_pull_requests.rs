use std::collections::BTreeMap;
use std::time::Duration;

use attn_protocol::{
    AuthorsUpdatedMessage, Desktop, FetchPRDetailsResultMessage, HarnessCatalogMessage,
    InitialStateMessage, ModuleScreen, ModuleSourceEvent, PR, PRsUpdatedMessage, Profile,
    ProfileID, ReposUpdatedMessage, SpawnResultMessage, TilePoint, TileRequestMessage,
};
use attn_testkit::tree::{below, pane, row};
use attn_testkit::{Daemon, Target, World, message};
use rune::{Key, KeyEvent, Mods};
use serde_json::json;

use super::queue::one_desktop;
use super::sidebar::session;

const PULL_REQUESTS_LUAU: &str =
    include_str!("../../../../../internal/modules/builtin/pull-requests/pull-requests.luau");

pub(super) fn pull_requests_module() -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "pull-requests".into(),
        title: "Pull requests".into(),
        profile_id: ProfileID::new("work"),
        version: 0,
        built_in: Some(true),
        files: BTreeMap::from([(
            "pull-requests.luau".to_owned(),
            PULL_REQUESTS_LUAU.to_owned(),
        )]),
        screens: vec![ModuleScreen {
            name: "pull-requests".into(),
            place: attn_protocol::ModulePlace::Tile,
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
        role: attn_protocol::PRRole::from_wire(role),
        ..PR::default()
    }
}

fn open_prs_with_settings(prs: Vec<PR>, settings: &[(&str, &str)]) -> World {
    let mut state = one_desktop(vec![session("a1", "working")]);
    if !settings.is_empty() {
        state.settings = Some(
            settings
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
        );
    }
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

fn open_prs(prs: Vec<PR>) -> World {
    open_prs_with_settings(prs, &[])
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
    assert_eq!(
        world.opened_links(),
        vec!["https://github.com/acme/web/pull/42"],
        "Enter on PR should open its GitHub URL"
    );
    let mut visited_mine = pr(
        "pr-mine",
        "acme/web",
        42,
        "Ship home modules",
        "me",
        "author",
    );
    visited_mine.has_new_changes = false;
    visited_mine.approved_by_me = true;
    visited_mine.merge_queue_state = Some("MERGEABLE".into());
    visited_mine.merge_queue_position = Some(2);
    visited_mine.ci_status = Some("success".into());
    visited_mine.reason = "ci_failed".into();
    world.daemon.emit(PRsUpdatedMessage {
        prs: Some(vec![
            visited_mine,
            pr(
                "pr-rev-1",
                "acme/api",
                7,
                "Add health endpoint",
                "alice",
                "reviewer",
            ),
            pr(
                "pr-rev-2",
                "acme/api",
                8,
                "Bump deps",
                "dependabot[bot]",
                "reviewer",
            ),
        ]),
        ..PRsUpdatedMessage::new()
    });
    world.settle();
    let after_visit = super::drawn_words(&world, "tile.tile-prs").unwrap_or_default();
    assert!(
        !after_visit.contains("Updated"),
        "clearing has_new_changes should hide Updated tag: {after_visit}"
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
    world.gesture(|app| app.click(Target::key("home.prs.merge.cancel")));
    world.settle();
    assert!(world.daemon.sent_of("merge_pr").is_empty());
    assert!(
        world
            .screen()
            .find(Target::key("home.prs.merge.confirm"))
            .is_none()
    );

    press_key(&mut world, "m");
    press_key(&mut world, "escape");
    assert!(world.daemon.sent_of("merge_pr").is_empty());
    assert!(
        world
            .screen()
            .find(Target::key("home.prs.merge.confirm"))
            .is_none()
    );

    press_key(&mut world, "m");
    world.gesture(|app| app.click(Target::key("home.prs.merge.confirm")));
    world.settle();
    let merges = world.daemon.sent_of("merge_pr");
    assert_eq!(merges.len(), 1);
    assert_eq!(merges[0]["id"], "pr-mine");
    assert_eq!(merges[0]["method"], "squash");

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

    world.daemon.emit(AuthorsUpdatedMessage {
        authors: Some(vec![attn_protocol::AuthorState {
            author: "alice".into(),
            muted: true,
        }]),
        ..AuthorsUpdatedMessage::new()
    });
    world.settle();
    let after_author_mute = super::drawn_words(&world, "tile.tile-prs").unwrap_or_default();
    assert!(
        !after_author_mute.contains("Add health endpoint")
            && after_author_mute.contains("Bump deps"),
        "muting author should filter only that author's PRs: {after_author_mute}"
    );

    world.daemon.emit(ReposUpdatedMessage {
        repos: Some(vec![attn_protocol::RepoState {
            repo: "acme/api".into(),
            muted: true,
            ..attn_protocol::RepoState::default()
        }]),
        ..ReposUpdatedMessage::new()
    });
    world.settle();
    let after_repo_mute = super::drawn_words(&world, "tile.tile-prs").unwrap_or_default();
    assert!(
        !after_repo_mute.contains("Bump deps"),
        "muting repo should filter its PRs: {after_repo_mute}"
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
        profile_id: ProfileID::new("work"),
        kind: attn_protocol::DesktopKind::Home,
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
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: "work/home".into(),
            ..Profile::default()
        }]),
        desktops: Some(vec![home]),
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
            "Home desktop should draw {id}"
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
        (world.runtime().elements().iter()).all(|e| e.key.as_deref() != Some("palette.dialog"))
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
        profile_id: ProfileID::new("work"),
        version: 0,
        built_in: None,
        files: BTreeMap::from([("main.luau".to_owned(), plugin_script.to_owned())]),
        screens: vec![ModuleScreen {
            name: "main".into(),
            place: attn_protocol::ModulePlace::Tile,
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
        action: attn_protocol::TileAction::Press,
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
fn an_agents_button_or_key_approves_as_the_persons_and_an_edited_copy_asks_the_person_first() {
    let mut world = open_prs(vec![pr("pr-1", "acme/web", 42, "Ship it", "me", "author")]);
    world.daemon.on("approve_pr", |r| {
        json!({ "event": "pr_action_result", "action": "approve", "id": r["id"], "success": true })
    });
    let shipped = pull_requests_module();
    let mut edited = pull_requests_module();
    edited.version = 1;
    edited.title = "My pull requests".into();

    let mut approved = 0;
    for (copy, module, asks) in [
        ("shipped", shipped.clone(), false),
        ("edited", edited, true),
        ("restored", shipped, false),
    ] {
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
            world.settle();
            assert_eq!(asks_to_approve(&world), asks, "{copy} {way}");
            if asks {
                assert_eq!(world.daemon.sent_of("approve_pr").len(), approved);
                world.gesture(|app| app.click(Target::key("module.confirm.confirm")));
                world.settle();
            }
            approved += 1;
            let sent = world.daemon.sent_of("approve_pr").len();
            assert_eq!(sent, approved, "{copy} {way}");
        }
    }
}

fn branch_fetched(request: &attn_testkit::Request) -> serde_json::Value {
    message(FetchPRDetailsResultMessage {
        success: true,
        prs: Some(vec![PR {
            head_branch: Some("feature".into()),
            ..pr(
                request["id"].as_str().unwrap(),
                "victorarias/attn",
                10,
                "review this",
                "someone",
                "reviewer",
            )
        }]),
        ..FetchPRDetailsResultMessage::new()
    })
}

fn press_raw(world: &mut World, key: Key) {
    world.gesture(|app| {
        app.key(KeyEvent {
            key,
            mods: Mods::default(),
        });
    });
    world.settle();
}

#[test]
fn a_new_worktree_session_with_no_harness_picked_yet_asks_which_and_starts_the_one_chosen() {
    let mut world = open_prs_with_settings(
        vec![pr(
            "r1",
            "victorarias/attn",
            10,
            "review this",
            "someone",
            "reviewer",
        )],
        &[],
    );
    world
        .daemon
        .on("fetch_pr_details", branch_fetched)
        .on("spawn_session", |r| {
            message(SpawnResultMessage {
                id: attn_protocol::SessionID::new(r["id"].as_str().unwrap()),
                success: true,
                ..SpawnResultMessage::new()
            })
        });
    press_key(&mut world, "j");
    press_key(&mut world, "j");
    press_key(&mut world, "n");
    assert!(
        world
            .screen()
            .find(Target::key("harness-menu.claude"))
            .is_some()
    );
    for cmd in ["fetch_pr_details", "spawn_session"] {
        assert!(world.daemon.sent_of(cmd).is_empty(), "{cmd}");
    }
    press_raw(&mut world, Key::Down);
    press_raw(&mut world, Key::Enter);
    assert!(
        world
            .screen()
            .find(Target::key("harness-menu.claude"))
            .is_none(),
        "harness menu closes after pick"
    );
    let saved = world.daemon.sent_of("set_setting");
    assert!(
        saved
            .iter()
            .any(|m| m["key"] == "new_session_agent" && m["value"] == "codex"),
        "picking harness saves new_session_agent: {saved:?}"
    );
    let spawned = world.daemon.sent_of("spawn_session");
    assert_eq!(spawned.len(), 1);
    assert_eq!(spawned[0]["repository"], "github.com/victorarias/attn");
    assert_eq!(spawned[0]["worktree"]["branch"], "origin/feature");
    assert_eq!(spawned[0]["agent"], "codex");
}

#[test]
fn a_new_worktree_session_from_prs_is_one_launch_naming_the_repository_and_the_prs_branch() {
    let mut world = open_prs_with_settings(
        vec![pr(
            "r1",
            "victorarias/attn",
            10,
            "review this",
            "someone",
            "reviewer",
        )],
        &[("new_session_agent", "claude")],
    );
    world
        .daemon
        .on("fetch_pr_details", branch_fetched)
        .on("spawn_session", |r| {
            message(SpawnResultMessage {
                id: attn_protocol::SessionID::new(r["id"].as_str().unwrap()),
                success: true,
                ..SpawnResultMessage::new()
            })
        });
    press_key(&mut world, "j");
    press_key(&mut world, "j");
    press_key(&mut world, "n");
    press_key(&mut world, "n");
    world.advance(Duration::from_millis(600));
    assert_eq!(world.daemon.sent_of("fetch_pr_details").len(), 2);
    let spawned = world.daemon.sent_of("spawn_session");
    assert_eq!(spawned.len(), 2, "each open starts its own launch");
    assert_ne!(spawned[0]["id"], spawned[1]["id"]);
    assert_eq!(spawned[0]["repository"], "github.com/victorarias/attn");
    assert_eq!(spawned[0]["cwd"], "");
    assert!(spawned[0]["host"].is_null());
    assert_eq!(
        spawned[0]["worktree"],
        json!({"branch": "origin/feature", "existing": true})
    );
    assert_eq!(spawned[0]["label"], "attn#10");
    assert_eq!(spawned[0]["agent"], "claude");
    assert_eq!(spawned[0]["placement"]["desktop_id"], "d1");
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_new_worktree_session_that_cannot_start_says_why_and_can_be_tried_again() {
    let unknown = pr(
        "r1",
        "victorarias/attn",
        10,
        "review this",
        "someone",
        "reviewer",
    );
    let mut world = open_prs_with_settings(
        vec![PR {
            head_branch: Some("feature".into()),
            ..unknown.clone()
        }],
        &[("new_session_agent", "claude")],
    );
    let notice = |world: &World| {
        world
            .screen()
            .find(Target::key("notice.text"))
            .and_then(|n| n.name)
    };
    world.daemon.on("spawn_session", |r| {
        message(SpawnResultMessage {
            id: attn_protocol::SessionID::new(r["id"].as_str().unwrap()),
            success: false,
            error: Some("the worktree names no branch".into()),
            ..SpawnResultMessage::new()
        })
    });
    press_key(&mut world, "j");
    press_key(&mut world, "j");
    press_key(&mut world, "n");
    assert_eq!(
        notice(&world).as_deref(),
        Some("the worktree names no branch")
    );

    world.daemon.emit(PRsUpdatedMessage {
        prs: Some(vec![unknown.clone()]),
        ..PRsUpdatedMessage::new()
    });
    world.daemon.on("fetch_pr_details", |_| {
        message(FetchPRDetailsResultMessage {
            success: false,
            error: Some("API rate limit exceeded".into()),
            ..FetchPRDetailsResultMessage::new()
        })
    });
    world.settle();
    press_key(&mut world, "n");
    assert!(
        notice(&world)
            .is_some_and(|n| n.contains("Failed to fetch PR details. API rate limit exceeded")),
        "{:?}",
        notice(&world)
    );

    world.daemon.on("fetch_pr_details", move |_| {
        message(FetchPRDetailsResultMessage {
            success: true,
            prs: Some(vec![unknown.clone()]),
            ..FetchPRDetailsResultMessage::new()
        })
    });
    press_key(&mut world, "n");
    assert!(
        notice(&world).is_some_and(|n| n.contains("PR branch information not available.")),
        "{:?}",
        notice(&world)
    );
    assert_eq!(world.daemon.sent_of("spawn_session").len(), 1);
    world.advance(Duration::from_secs(7));
    assert_eq!(notice(&world), None);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn two_pr_worktree_fetches_answered_out_of_order_each_launch_their_own_branch() {
    let alpha = pr(
        "r1",
        "acme/alpha",
        10,
        "alpha change",
        "someone",
        "reviewer",
    );
    let beta = pr("r2", "acme/beta", 20, "beta change", "someone", "reviewer");
    let mut world = open_prs_with_settings(
        vec![alpha.clone(), beta.clone()],
        &[("new_session_agent", "claude")],
    );
    world.daemon.on("fetch_pr_details", |_| ());
    world.daemon.on("spawn_session", |r| {
        message(SpawnResultMessage {
            id: attn_protocol::SessionID::new(r["id"].as_str().unwrap()),
            success: true,
            ..SpawnResultMessage::new()
        })
    });
    press_key(&mut world, "j");
    press_key(&mut world, "j");
    press_key(&mut world, "n");
    press_key(&mut world, "j");
    press_key(&mut world, "j");
    press_key(&mut world, "n");
    assert_eq!(world.daemon.sent_of("fetch_pr_details").len(), 2);

    let beta_ready = PR {
        head_branch: Some("beta-fix".into()),
        ..beta.clone()
    };
    world.daemon.emit(FetchPRDetailsResultMessage {
        success: true,
        prs: Some(vec![alpha.clone(), beta_ready.clone()]),
        ..FetchPRDetailsResultMessage::new()
    });
    world.settle();
    let spawned = world.daemon.sent_of("spawn_session");
    assert_eq!(spawned.len(), 1);
    assert_eq!(spawned[0]["repository"], "github.com/acme/beta");
    assert_eq!(spawned[0]["worktree"]["branch"], "origin/beta-fix");
    assert!(
        world.screen().find(Target::key("notice.text")).is_none(),
        "beta response must not raise a failure notice for pending alpha"
    );

    let alpha_ready = PR {
        head_branch: Some("alpha-fix".into()),
        ..alpha
    };
    world.daemon.emit(FetchPRDetailsResultMessage {
        success: true,
        prs: Some(vec![alpha_ready, beta_ready]),
        ..FetchPRDetailsResultMessage::new()
    });
    world.settle();
    let spawned = world.daemon.sent_of("spawn_session");
    assert_eq!(spawned.len(), 2);
    assert_eq!(spawned[1]["repository"], "github.com/acme/alpha");
    assert_eq!(spawned[1]["worktree"]["branch"], "origin/alpha-fix");
}

#[test]
fn a_row_pressed_with_command_and_shift_opens_the_pull_request_in_a_browser_tile_beside_the_list() {
    let mine = pr("pr-mine", "acme/web", 42, "Ship it", "me", "author");
    super::browser::scripted();
    let mut world = open_prs(vec![mine]);
    world.gesture(|app| {
        app.hold(Mods {
            cmd: true,
            shift: true,
            logo: attn_testkit::mac(),
            ctrl: !attn_testkit::mac(),
            ..Mods::default()
        })
    });
    world.gesture(|app| app.click(Target::key("tile.tile-prs:pr.pr-mine")));
    world.gesture(|app| app.hold(Mods::default()));
    world.settle();

    assert!(world.opened_links().is_empty());
    let docked = world.daemon.sent_of("desktop_dock_tile");
    assert_eq!(docked.len(), 1);
    assert_eq!(docked[0]["tile_kind"], "browser");
    assert_eq!(
        docked[0]["tile_params"],
        "https://github.com/acme/web/pull/42"
    );
}

#[test]
fn a_merged_pull_request_leaves_the_list_at_once_and_a_refused_merge_keeps_its_row() {
    let rows = || {
        vec![
            pr("pr-done", "acme/web", 1, "Merge me", "me", "author"),
            pr("pr-held", "acme/web", 2, "Blocked", "me", "author"),
        ]
    };
    let mut world = open_prs(rows());
    world.daemon.on("merge_pr", |r| {
        let success = r["id"] == "pr-done";
        json!({
            "event": "pr_action_result",
            "action": "merge",
            "id": r["id"],
            "success": success,
            "error": (!success).then_some("a required check failed"),
        })
    });
    for id in ["pr-done", "pr-held"] {
        world.gesture(|app| app.click(Target::key(format!("tile.tile-prs:pr.{id}.merge"))));
        world.gesture(|app| app.click(Target::key("home.prs.merge.confirm")));
        world.settle();
    }
    world.daemon.emit(PRsUpdatedMessage {
        prs: Some(rows()),
        ..PRsUpdatedMessage::new()
    });
    world.settle();

    let words = super::drawn_words(&world, "tile.tile-prs").unwrap_or_default();
    assert!(!words.contains("Merge me"), "{words}");
    assert!(words.contains("Blocked"), "{words}");
}
