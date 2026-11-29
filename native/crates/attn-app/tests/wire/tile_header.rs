use std::time::Duration;

use attn_app::{Action, Binding, Keymap};
use attn_protocol::{
    ActorView, AutomationProvenance, ClosedDispatcher, CommandUsage, Desktop, DesktopPane,
    GetCommandUsageResultMessage, InitialStateMessage, OutpostInfo, OutpostsUpdatedMessage,
    Profile, ProfileArrangementChangedMessage, PullRequestProvenance,
    RecordCommandUsageResultMessage, Seed, SeedWaitView, Session, SessionAttention,
    SessionDelegationRole, SessionLedgerEntry, SessionPullRequest, SessionStateChangedMessage,
    SessionUsage, SessionUsageModel, WaitTender, WakeCheck,
};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Daemon, Target, World, key_event, message};
use rune::{Key, KeyEvent, Mods, WheelEvent};

const SIZE: (f32, f32) = (1600.0, 900.0);
const DESKTOP: &str = "work/desktop_1";
/// How far an agent header's second line keeps its pieces from the tile's end.
const SUBLINE_END: f32 = 8.0;

fn session(id: &str, label: &str, usage: Option<SessionUsage>) -> Session {
    Session {
        id: format!("s-{id}"),
        label: label.into(),
        directory: format!("/work/{id}"),
        profile_id: "work".into(),
        usage,
        ..Session::default()
    }
}

fn model_usage(purpose: &str, counts: SessionUsageModel) -> SessionUsageModel {
    SessionUsageModel {
        model: "claude-opus-5".into(),
        purpose: purpose.into(),
        ..counts
    }
}

fn usage(cost: Option<f64>, unpriced: bool, tokens: i64) -> SessionUsage {
    SessionUsage {
        total_tokens: tokens,
        cost_usd: cost,
        has_unpriced_usage: unpriced,
        models: vec![model_usage(
            "agent",
            SessionUsageModel {
                input_tokens: 4,
                output_tokens: tokens - 4,
                total_tokens: tokens,
                cost_usd: cost,
                has_unpriced_usage: unpriced,
                ..SessionUsageModel::default()
            },
        )],
        ..SessionUsage::default()
    }
}

fn priced(cost: f64) -> SessionUsage {
    usage(Some(cost), false, 1_000)
}

fn agent_pane(id: &str) -> DesktopPane {
    DesktopPane {
        desktop_id: DESKTOP.into(),
        pane_id: id.into(),
        runtime_id: format!("r-{id}"),
        session_id: format!("s-{id}"),
        kind: "agent".into(),
        ..DesktopPane::default()
    }
}

fn desktop(active: &str) -> Desktop {
    Desktop {
        id: DESKTOP.into(),
        profile_id: "work".into(),
        name: "Desktop 1".into(),
        shortcut_slot: Some(1),
        order_key: "1".into(),
        tree_json: row(vec![pane("a"), pane("b")]).to_string(),
        active_pane_id: active.into(),
        panes: vec![agent_pane("a"), agent_pane("b")],
        revision: 1,
        ..Desktop::default()
    }
}

fn profile() -> Profile {
    Profile {
        id: "work".into(),
        name: "Work".into(),
        current_desktop_id: DESKTOP.into(),
        ..Profile::default()
    }
}

fn start(a: Session, b: Session) -> World {
    start_with(vec![a, b])
}

/// The two tiles show the first two of `sessions`; the rest run off screen.
fn start_with(sessions: Vec<Session>) -> World {
    start_on(sessions, vec![desktop("a")])
}

fn start_on(sessions: Vec<Session>, desktops: Vec<Desktop>) -> World {
    start_from(InitialStateMessage {
        desktops: Some(desktops),
        sessions: Some(sessions),
        ..InitialStateMessage::new()
    })
}

fn start_from(state: InitialStateMessage) -> World {
    start_sized_from(state, SIZE)
}

fn start_sized_from(state: InitialStateMessage, size: (f32, f32)) -> World {
    let daemon = Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some("work".into()),
        profiles: Some(vec![profile()]),
        ..state
    });
    daemon
        .on("get_command_usage", |r| {
            message(GetCommandUsageResultMessage {
                request_id: r["request_id"].as_str().unwrap().into(),
                profile_id: r["profile_id"].as_str().unwrap().into(),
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

fn changes(world: &mut World, session: Session) {
    world.daemon.emit(SessionStateChangedMessage {
        session,
        ..SessionStateChangedMessage::new()
    });
    world.settle();
}

fn badge(world: &World, leaf: &str) -> Option<String> {
    world
        .screen()
        .find(Target::key(format!("tile.{leaf}.usage")))
        .map(|n| n.name.unwrap_or_default())
}

fn breakdown(world: &World, leaf: &str) -> Option<String> {
    world
        .screen()
        .find(Target::key(format!("tile.{leaf}.usage.popover")))
        .map(|_| texts(world, &format!("tile.{leaf}.usage.popover")).join("\n"))
}

fn texts(world: &World, key: &str) -> Vec<String> {
    world
        .screen()
        .descendants(Target::key(key))
        .into_iter()
        .filter_map(|n| n.name)
        .collect()
}

fn middle(world: &World, key: &str) -> (f32, f32) {
    let [x, y, w, h] = world
        .runtime()
        .presented(key)
        .unwrap_or_else(|| panic!("{key} is drawn"))
        .0;
    (x + w / 2.0, y + h / 2.0)
}

fn rest_on(world: &mut World, key: &str) {
    let at = middle(world, key);
    world.gesture(|app| app.move_to(at));
}

fn key(world: &mut World, key: Key) {
    world.gesture(|app| {
        app.key(KeyEvent {
            key,
            mods: Mods::default(),
        })
    });
}

fn run_command(world: &mut World, query: &str) {
    let ev = match Keymap::from_setting(None, attn_testkit::platform())
        .binding(&Action::UiCommandPalette)
    {
        Some(Binding::Chord(chord)) => key_event(&chord),
        other => panic!("the command palette has no single chord: {other:?}"),
    };
    world.gesture(|app| app.key(ev));
    let query = query.to_owned();
    world.gesture(|app| app.type_text(&query));
    key(world, Key::Enter);
}

fn rest(world: &mut World) {
    world.advance(Duration::from_secs(2));
    assert!(world.runtime_rests_for(Duration::from_secs(30)));
}

#[test]
fn a_headers_usage_reads_its_cost_to_the_cent_under_a_cent_partly_priced_or_as_compact_tokens() {
    for (name, usage, label) in [
        ("dollars", priced(1.234), "Session usage $1.23"),
        ("under a cent", priced(0.004), "Session usage <$0.01"),
        (
            "partly priced",
            usage(Some(1.234), true, 1_000),
            "Session usage $1.23*, some usage has no price",
        ),
        (
            "no price",
            usage(None, true, 184_000),
            "Session usage 184k tokens, some usage has no price",
        ),
    ] {
        let world = start(
            session("a", "ledger sweep", Some(usage)),
            session("b", "docs", None),
        );
        assert_eq!(badge(&world, "a").as_deref(), Some(label), "{name}");
    }
}

#[test]
fn a_header_shows_no_cost_before_usage_or_while_it_is_incomplete_and_follows_fresh_usage() {
    let mut world = start(
        session("a", "ledger sweep", None),
        session("b", "docs", None),
    );
    assert_eq!(badge(&world, "a"), None);

    changes(&mut world, session("a", "ledger sweep", Some(priced(0.42))));
    assert_eq!(badge(&world, "a").as_deref(), Some("Session usage $0.42"));

    changes(&mut world, session("a", "ledger sweep", Some(priced(0.73))));
    assert_eq!(badge(&world, "a").as_deref(), Some("Session usage $0.73"));

    let incomplete = SessionUsage {
        measurement_incomplete: Some(true),
        ..priced(0.73)
    };
    changes(&mut world, session("a", "ledger sweep", Some(incomplete)));
    assert_eq!(badge(&world, "a"), None);
    rest(&mut world);
}

#[test]
fn the_usage_breakdown_counts_each_model_exactly_with_the_guardian_beside_the_agent_and_why_some_is_unpriced()
 {
    let usage = SessionUsage {
        total_tokens: 186_197,
        cost_usd: Some(1.2345),
        has_unpriced_usage: true,
        models: vec![
            model_usage(
                "agent",
                SessionUsageModel {
                    input_tokens: 12_345,
                    output_tokens: 6_789,
                    cache_read_tokens: 150_000,
                    cache_write_5m_tokens: 10_000,
                    cache_write_1h_tokens: 5_000,
                    cache_write_unclassified_tokens: 187,
                    total_tokens: 184_321,
                    cost_usd: Some(1.234),
                    has_unpriced_usage: true,
                    unpriced_reason: Some("Cache write duration is unavailable.".into()),
                    ..SessionUsageModel::default()
                },
            ),
            model_usage(
                "guardian",
                SessionUsageModel {
                    input_tokens: 1_746,
                    output_tokens: 130,
                    total_tokens: 1_876,
                    cost_usd: Some(0.0005),
                    ..SessionUsageModel::default()
                },
            ),
        ],
        ..SessionUsage::default()
    };
    let mut world = start(
        session("a", "ledger sweep", Some(usage)),
        session("b", "docs", None),
    );
    rest_on(&mut world, "tile.a.usage");
    world.advance(Duration::from_millis(160));

    let shown = breakdown(&world, "a").expect("the breakdown opens");
    for line in [
        "186,197 tokens",
        "$1.23*",
        "claude-opus-5",
        "184,321 tokens · $1.23*",
        "12,345",
        "6,789",
        "150,000",
        "187",
        "Guardian · claude-opus-5",
        "1,876 tokens · <$0.01",
        "1,746",
        "* Cache write duration is unavailable.",
    ] {
        assert!(shown.lines().any(|l| l == line), "{line:?} in {shown}");
    }
    assert!(
        !shown.contains("esc close"),
        "a preview has no close hint: {shown}"
    );
}

#[test]
fn the_usage_badge_reads_as_expanded_while_its_breakdown_is_open() {
    let mut world = start(
        session("a", "ledger sweep", Some(priced(0.42))),
        session("b", "docs", None),
    );
    let expanded = |world: &World| {
        world
            .screen()
            .get(Target::key("tile.a.usage"))
            .is("expanded")
    };
    assert!(!expanded(&world));
    rest_on(&mut world, "tile.a.usage");
    world.advance(Duration::from_millis(160));
    assert!(breakdown(&world, "a").is_some());
    assert!(expanded(&world));
    rest_on(&mut world, "tile.b.header");
    world.advance(Duration::from_millis(400));
    assert_eq!(breakdown(&world, "a"), None);
    assert!(!expanded(&world));
    rest(&mut world);
}

#[test]
fn the_usage_preview_waits_for_the_pointer_to_rest_and_stays_open_while_the_pointer_moves_into_it()
{
    let mut world = start(
        session("a", "ledger sweep", Some(priced(0.42))),
        session("b", "docs", None),
    );
    rest_on(&mut world, "tile.a.usage");
    world.advance(Duration::from_millis(100));
    assert_eq!(breakdown(&world, "a"), None);
    world.advance(Duration::from_millis(60));
    assert!(breakdown(&world, "a").is_some());

    rest_on(&mut world, "tile.a.usage.popover");
    world.advance(Duration::from_millis(400));
    assert!(
        breakdown(&world, "a").is_some(),
        "the preview stays while the pointer is on it"
    );

    rest_on(&mut world, "tile.b");
    world.advance(Duration::from_millis(240));
    assert_eq!(breakdown(&world, "a"), None);
    rest(&mut world);
}

#[test]
fn a_press_on_the_usage_pins_its_breakdown_until_escape_or_a_second_press() {
    let mut world = start(
        session("a", "ledger sweep", Some(priced(0.42))),
        session("b", "docs", None),
    );
    world.gesture(|app| app.click(Target::key("tile.a.usage")));
    let pinned = breakdown(&world, "a").expect("a press pins the breakdown");
    assert!(pinned.contains("esc close"), "{pinned}");

    rest_on(&mut world, "tile.b");
    world.advance(Duration::from_millis(400));
    assert!(
        breakdown(&world, "a").is_some(),
        "a pinned breakdown outlasts the pointer"
    );

    key(&mut world, Key::Escape);
    assert_eq!(breakdown(&world, "a"), None);

    let at = middle(&world, "tile.a.usage");
    world.gesture(|app| app.click_at(at));
    assert!(breakdown(&world, "a").is_some());
    world.gesture(|app| app.click_at(at));
    assert_eq!(breakdown(&world, "a"), None, "a second press closes it");
    rest(&mut world);
}

#[test]
fn the_command_palette_pins_the_usage_of_the_agent_on_screen_and_each_later_request_opens_it_again()
{
    let mut world = start(
        session("a", "ledger sweep", Some(usage(Some(0.42), false, 1_111))),
        session("b", "docs sweep", Some(usage(Some(0.42), false, 2_222))),
    );
    run_command(&mut world, "ledger sweep usage");
    let pinned = breakdown(&world, "a").expect("the command pins the breakdown");
    assert!(
        pinned.contains("1,111 tokens") && pinned.contains("esc close"),
        "{pinned}"
    );
    key(&mut world, Key::Escape);
    assert_eq!(breakdown(&world, "a"), None);

    run_command(&mut world, "ledger sweep usage");
    assert!(breakdown(&world, "a").is_some_and(|b| b.contains("1,111 tokens")));
    key(&mut world, Key::Escape);

    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: profile(),
        desktops: vec![desktop("b")],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    run_command(&mut world, "docs sweep usage");
    assert!(breakdown(&world, "b").is_some_and(|b| b.contains("2,222 tokens")));
    assert_eq!(breakdown(&world, "a"), None);
    rest(&mut world);
}

#[test]
fn a_pinned_or_previewed_breakdown_goes_with_its_tile_and_its_usage_and_does_not_come_back_on_its_own()
 {
    let mut world = start(
        session("a", "ledger sweep", Some(priced(0.42))),
        session("b", "docs", None),
    );
    let other = Desktop {
        id: "work/desktop_2".into(),
        name: "Desktop 2".into(),
        shortcut_slot: Some(2),
        order_key: "2".into(),
        tree_json: String::new(),
        active_pane_id: String::new(),
        panes: vec![],
        ..desktop("a")
    };
    let show = |world: &mut World, current: &str| {
        world.daemon.emit(ProfileArrangementChangedMessage {
            profile: Profile {
                current_desktop_id: current.into(),
                ..profile()
            },
            desktops: vec![desktop("a"), other.clone()],
            ..ProfileArrangementChangedMessage::new()
        });
        world.settle();
    };

    world.gesture(|app| app.click(Target::key("tile.a.usage")));
    assert!(breakdown(&world, "a").is_some());
    show(&mut world, "work/desktop_2");
    show(&mut world, DESKTOP);
    assert_eq!(
        breakdown(&world, "a"),
        None,
        "a pin ends when its tile leaves the screen"
    );

    rest_on(&mut world, "tile.a.usage");
    world.advance(Duration::from_millis(160));
    assert!(breakdown(&world, "a").is_some());
    show(&mut world, "work/desktop_2");
    show(&mut world, DESKTOP);
    assert_eq!(
        breakdown(&world, "a"),
        None,
        "a preview ends when its tile leaves the screen"
    );

    world.gesture(|app| app.click(Target::key("tile.a.usage")));
    let incomplete = SessionUsage {
        measurement_incomplete: Some(true),
        ..priced(0.42)
    };
    changes(&mut world, session("a", "ledger sweep", Some(incomplete)));
    changes(&mut world, session("a", "ledger sweep", Some(priced(0.42))));
    assert_eq!(
        breakdown(&world, "a"),
        None,
        "a pin ends when its usage goes"
    );
    rest(&mut world);
}

#[test]
fn a_press_outside_a_pinned_breakdown_closes_it() {
    let mut world = start(
        session("a", "ledger sweep", Some(priced(0.42))),
        session("b", "docs", None),
    );
    let id = middle(&world, "tile.b.id");
    world.gesture(|app| app.click(Target::key("tile.a.usage")));
    assert!(breakdown(&world, "a").is_some());
    world.gesture(|app| app.click_at(id));
    assert_eq!(breakdown(&world, "a"), None);
    assert_eq!(
        world.clipboard.text().map(|t| t.to_string()).as_deref(),
        Some("s-b"),
        "the press that closed the breakdown also pressed what it landed on"
    );
    rest(&mut world);
}

fn pull_request(number: i64, state: &str, created: &str) -> SessionPullRequest {
    SessionPullRequest {
        repository: "github.com/victorarias/attn".into(),
        number,
        url: format!("https://github.com/victorarias/attn/pull/{number}"),
        title: Some(format!("Change {number}")),
        created_at: created.into(),
        state: state.into(),
        ..SessionPullRequest::default()
    }
}

fn with_pull_requests(prs: Vec<SessionPullRequest>) -> Session {
    Session {
        pull_requests: Some(prs),
        ..session("a", "ledger sweep", None)
    }
}

fn details(world: &World) -> Option<String> {
    world
        .screen()
        .find(Target::key("tile.a.details.popover"))
        .map(|n| {
            let mut lines = vec![n.name.unwrap_or_default()];
            lines.extend(texts(world, "tile.a.details.popover"));
            lines.join("\n")
        })
}

#[test]
fn an_automations_header_names_its_definition_and_the_pull_request_it_reviews_and_opens_it_beside_the_sessions_own()
 {
    let reviewing = Session {
        automation: Some(AutomationProvenance {
            run_id: "run-1".into(),
            definition_id: 1,
            definition_name: "Requested PR review - GPT Sol medium".into(),
            trigger_type: "github_review_requested".into(),
            pull_request: Some(PullRequestProvenance {
                repository: "ghe.example.net/feeds/feed-nexus-web".into(),
                number: 101,
                url: "https://ghe.example.net/feeds/feed-nexus-web/pull/101".into(),
                title: Some("Fix validation race".into()),
                head_sha: "82f1c7a".into(),
            }),
            ..AutomationProvenance::default()
        }),
        pull_requests: Some(vec![SessionPullRequest {
            ci_status: Some("failure".into()),
            ..pull_request(71, "open", "2026-08-30T12:00:00Z")
        }]),
        ..session("a", "feed-nexus-web#101 · gpt-5.6-sol", Some(priced(2.61)))
    };
    let mut world = start(reviewing, session("b", "docs", None));
    world.resize((2200.0, SIZE.1));
    let shown = texts(&world, "tile.a.provenance");
    for piece in [
        "⚡ Automation",
        "GPT Sol medium",
        "Open pull request feed-nexus-web#101",
        "Fix validation race",
        "⎇ PR",
        "Pull request attn#71 details",
        "checks failed",
    ] {
        assert!(shown.iter().any(|s| s == piece), "{piece:?} in {shown:?}");
    }
    assert_eq!(badge(&world, "a").as_deref(), Some("Session usage $2.61"));

    world.gesture(|app| app.click(Target::key("tile.a.automation.target")));
    assert_eq!(
        world.opened_links(),
        ["https://ghe.example.net/feeds/feed-nexus-web/pull/101"]
    );
    rest(&mut world);
}

#[test]
fn a_header_names_the_sessions_best_pull_request_with_its_status_and_none_when_all_are_closed() {
    let mut open = pull_request(71, "open", "2026-08-30T12:00:00Z");
    open.ci_status = Some("failure".into());
    let world = start(
        with_pull_requests(vec![
            pull_request(70, "merged", "2026-08-31T12:00:00Z"),
            open,
            pull_request(69, "closed", "2026-09-01T12:00:00Z"),
        ]),
        Session {
            pull_requests: Some(vec![pull_request(5, "closed", "2026-08-30T12:00:00Z")]),
            ..session("b", "docs", None)
        },
    );
    let shown = texts(&world, "tile.a.provenance");
    for piece in [
        "⎇ PR",
        "Pull request attn#71 details",
        "checks failed",
        "Change 71",
    ] {
        assert!(shown.iter().any(|s| s == piece), "{piece:?} in {shown:?}");
    }
    assert!(
        world
            .screen()
            .find(Target::key("tile.b.provenance"))
            .is_none()
    );
}

#[test]
fn the_pull_request_details_open_on_hover_and_close_soon_after_the_pointer_leaves_them() {
    let mut world = start(
        with_pull_requests(vec![pull_request(71, "open", "2026-08-30T12:00:00Z")]),
        session("b", "docs", None),
    );
    rest_on(&mut world, "tile.a.details");
    let shown = details(&world).expect("the details open at once");
    for line in [
        "Pull request attn#71",
        "Change 71",
        "Waiting for GitHub",
        "victorarias/attn#71",
        &format!("{} use the keyboard", shortcut_caps()),
    ] {
        assert!(shown.lines().any(|l| l == line), "{line:?} in {shown}");
    }
    assert!(
        !shown.contains("copy link"),
        "a hovered popover names only the keys it takes: {shown}"
    );
    for pressed in [Key::Enter, Key::Text("c".into())] {
        key(&mut world, pressed);
    }
    assert_eq!(
        typed_into(&world, "r-a"),
        ["\r", "c"],
        "and leaves the rest to the terminal"
    );
    assert!(world.opened_links().is_empty());
    assert!(
        world
            .screen()
            .find(Target::role("list").name("Pull requests from this session"))
            .is_none(),
        "one pull request has no list to pick from"
    );
    rest_on(&mut world, "tile.a.details.popover");
    world.advance(Duration::from_millis(400));
    assert!(
        details(&world).is_some(),
        "the details stay while the pointer is on them"
    );
    rest_on(&mut world, "tile.b");
    world.advance(Duration::from_millis(100));
    assert!(details(&world).is_some());
    world.advance(Duration::from_millis(20));
    assert_eq!(details(&world), None);
    rest(&mut world);
}

#[test]
fn pinned_pull_request_details_pick_with_the_arrows_open_with_return_and_copy_with_c() {
    let mut first = pull_request(71, "open", "2026-08-30T12:00:00Z");
    first.status_fetched_at = Some("2026-08-30T12:05:00Z".into());
    first.ci_status = Some("success".into());
    first.review_status = Some("approved".into());
    first.mergeable_state = Some("clean".into());
    let mut world = start(
        with_pull_requests(vec![
            first,
            pull_request(60, "merged", "2026-08-01T12:00:00Z"),
        ]),
        session("b", "docs", None),
    );
    world.gesture(|app| app.click(Target::key("tile.a.details")));
    let shown = details(&world).expect("a press pins the details");
    for line in ["Ready to merge", "↑ ↓ move", "↵ open", "C copy link"] {
        assert!(shown.lines().any(|l| l == line), "{line:?} in {shown}");
    }

    key(&mut world, Key::Down);
    assert!(details(&world).is_some_and(|d| d.starts_with("Pull request attn#60")));
    key(&mut world, Key::Enter);
    assert_eq!(
        world.opened_links(),
        ["https://github.com/victorarias/attn/pull/60"]
    );
    world.gesture(|app| {
        app.key(KeyEvent {
            key: Key::Text("c".into()),
            mods: Mods {
                cmd: true,
                ..Mods::default()
            },
        })
    });
    assert_eq!(
        world.clipboard.text().map(|t| t.to_string()),
        None,
        "a held modifier leaves c to the app"
    );
    world.gesture(|app| {
        app.key(KeyEvent {
            key: Key::Text("c".into()),
            mods: Mods::default(),
        })
    });
    assert_eq!(
        world.clipboard.text().map(|t| t.to_string()).as_deref(),
        Some("https://github.com/victorarias/attn/pull/60")
    );
    key(&mut world, Key::Up);
    assert!(details(&world).is_some_and(|d| d.starts_with("Pull request attn#71")));

    key(&mut world, Key::Escape);
    assert_eq!(details(&world), None);
    world.advance(Duration::from_millis(500));
    assert_eq!(
        details(&world),
        None,
        "Escape under a still pointer leaves the details closed"
    );
    rest(&mut world);
}

#[test]
fn a_headers_pull_request_status_names_the_first_thing_in_its_way() {
    let mut world = start(
        with_pull_requests(vec![pull_request(71, "open", "2026-08-30T12:00:00Z")]),
        session("b", "docs", None),
    );
    let with =
        |number: i64, state: &str, ci: Option<&str>, review: Option<&str>, merge: Option<&str>| {
            let mut pr = pull_request(number, state, "2026-08-30T12:00:00Z");
            pr.ci_status = ci.map(Into::into);
            pr.review_status = review.map(Into::into);
            pr.mergeable_state = merge.map(Into::into);
            pr
        };
    for (case, prs, named, status) in [
        (
            "the newest of several open ones",
            vec![
                pull_request(71, "open", "2026-08-30T10:00:00Z"),
                pull_request(74, "open", "2026-08-30T12:00:00Z"),
            ],
            "attn#74",
            "open",
        ),
        (
            "an open one over a newer merged one",
            vec![
                pull_request(74, "merged", "2026-08-30T14:00:00Z"),
                with(71, "open", Some("pending"), None, None),
            ],
            "attn#71",
            "checks running",
        ),
        (
            "a draft over a newer merged one",
            vec![
                pull_request(71, "merged", "2026-08-30T13:00:00Z"),
                pull_request(74, "draft", "2026-08-30T12:00:00Z"),
            ],
            "attn#74",
            "draft",
        ),
        (
            "conflicts before failing checks or requested changes",
            vec![with(
                71,
                "open",
                Some("failure"),
                Some("changes_requested"),
                Some("dirty"),
            )],
            "attn#71",
            "conflicts",
        ),
        (
            "failing checks before requested changes",
            vec![with(
                71,
                "open",
                Some("failure"),
                Some("changes_requested"),
                None,
            )],
            "attn#71",
            "checks failed",
        ),
        (
            "requested changes while checks still run",
            vec![with(
                71,
                "open",
                Some("pending"),
                Some("changes_requested"),
                None,
            )],
            "attn#71",
            "changes requested",
        ),
        (
            "ready to merge once approved with a clean merge",
            vec![with(71, "open", None, Some("approved"), Some("clean"))],
            "attn#71",
            "ready to merge",
        ),
        (
            "only approved while the merge is blocked",
            vec![with(71, "open", None, Some("approved"), Some("blocked"))],
            "attn#71",
            "approved",
        ),
        (
            "only approved while its branch is behind the base",
            vec![with(71, "open", None, Some("approved"), Some("behind"))],
            "attn#71",
            "approved",
        ),
        (
            "ready to merge once approved with a merge that runs hooks",
            vec![with(71, "open", None, Some("approved"), Some("has_hooks"))],
            "attn#71",
            "ready to merge",
        ),
        (
            "merged whatever its checks did",
            vec![with(71, "merged", Some("failure"), None, None)],
            "attn#71",
            "merged",
        ),
        (
            "a merged one when no open one is left",
            vec![
                pull_request(71, "merged", "2026-08-30T10:00:00Z"),
                pull_request(74, "closed", "2026-08-30T12:00:00Z"),
            ],
            "attn#71",
            "merged",
        ),
    ] {
        changes(&mut world, with_pull_requests(prs));
        let shown = texts(&world, "tile.a.provenance");
        let details = format!("Pull request {named} details");
        assert!(shown.contains(&details), "{case}: {details:?} in {shown:?}");
        assert!(
            shown.iter().any(|s| s == status),
            "{case}: {status:?} in {shown:?}"
        );
    }
    rest(&mut world);
}

#[test]
fn the_details_list_every_pull_request_open_then_merged_then_closed_newest_first_and_open_one_from_its_title()
 {
    let mut world = start(
        with_pull_requests(vec![
            pull_request(60, "closed", "2026-08-30T15:00:00Z"),
            pull_request(68, "merged", "2026-08-30T09:00:00Z"),
            pull_request(72, "open", "2026-08-30T10:00:00Z"),
            pull_request(74, "open", "2026-08-30T14:00:00Z"),
            pull_request(69, "merged", "2026-08-30T11:00:00Z"),
        ]),
        session("b", "docs", None),
    );
    world.gesture(|app| app.click(Target::key("tile.a.details")));
    let listed: Vec<String> = world
        .screen()
        .children(Target::role("list").name("Pull requests from this session"))
        .into_iter()
        .filter_map(|n| n.name?.split(' ').next().map(str::to_owned))
        .collect();
    assert_eq!(listed, ["#74", "#72", "#69", "#68", "#60"]);
    assert_eq!(
        world
            .screen()
            .find(Target::role("button").name("Change 74"))
            .and_then(|n| n.description)
            .as_deref(),
        Some("Open attn#74 on GitHub")
    );

    world.gesture(|app| app.click(Target::role("button").name("Change 74")));
    assert_eq!(
        world.opened_links(),
        ["https://github.com/victorarias/attn/pull/74"]
    );
    rest(&mut world);
}

fn delegate_of(id: &str, label: &str, dispatcher: &str) -> Session {
    Session {
        agent: "codex".into(),
        dispatcher_session_id: Some(format!("s-{dispatcher}")),
        ..session(id, label, None)
    }
}

fn chain(world: &World) -> Option<Vec<String>> {
    world
        .screen()
        .find(Target::role("dialog").name("Delegation chain"))
        .map(|_| {
            world
                .screen()
                .children(Target::role("tree").name("Agents in delegation chain"))
                .into_iter()
                .filter_map(|n| n.name)
                .collect()
        })
}

fn chain_levels(world: &World) -> Vec<(String, u64)> {
    world
        .screen()
        .children(Target::role("tree").name("Agents in delegation chain"))
        .into_iter()
        .map(|n| {
            let name = n.name.unwrap_or_default();
            let short = name.split(" · ").next().unwrap_or_default().to_owned();
            (short, n.level.unwrap_or(0))
        })
        .collect()
}

fn role_button(world: &World) -> Option<String> {
    world.screen().find(Target::key("tile.a.role"))?.name
}

#[test]
fn a_role_that_arrives_after_the_header_shows_and_its_chain_opens_the_agents_it_links() {
    let mut world = start_with(vec![
        session("a", "ledger sweep", None),
        session("b", "docs", None),
        session("dispatcher", "docs sweep", None),
        delegate_of("delegate", "glossary rework", "a"),
    ]);
    assert_eq!(
        role_button(&world),
        Some("Show delegation chain for ledger sweep".into()),
        "a session with a delegate is in a chain before it has a role"
    );
    assert!(world.screen().find(Target::key("tile.b.role")).is_none());

    changes(
        &mut world,
        Session {
            dispatcher_session_id: Some("s-dispatcher".into()),
            delegation_role: Some(SessionDelegationRole {
                name: "Orchestrator".into(),
                ..SessionDelegationRole::default()
            }),
            ..session("a", "ledger sweep", None)
        },
    );
    assert_eq!(
        role_button(&world),
        Some("Orchestrator · Show delegation chain for ledger sweep".into())
    );

    world.gesture(|app| app.click(Target::key("tile.a.role")));
    assert_eq!(
        chain(&world).expect("a press pins the chain"),
        [
            "docs sweep · Unknown harness",
            "ledger sweep · Orchestrator · current",
            "glossary rework · Codex",
        ]
    );
    world.gesture(|app| app.click(Target::role("tree-item").name("docs sweep · Unknown harness")));
    assert_eq!(chain(&world), None);
    let shown = world.daemon.sent_of("desktop_show_session");
    assert_eq!(
        shown.last().map(|r| r["session_id"].clone()),
        Some("s-dispatcher".into())
    );
    rest(&mut world);
}

#[test]
fn a_pinned_chain_starts_on_its_agent_walks_with_the_arrows_home_and_end_and_opens_with_return() {
    let mut world = start_with(vec![
        delegate_of("a", "ledger sweep", "dispatcher"),
        session("b", "docs", None),
        session("dispatcher", "docs sweep", None),
        delegate_of("delegate", "glossary rework", "a"),
        delegate_of("sibling", "release notes", "dispatcher"),
    ]);
    let picked = |world: &World| {
        let keys: Vec<String> = (0..4)
            .map(|i| format!("tile.a.role.popover.agent.{i}"))
            .collect();
        let rows = chain(world).expect("the chain is open");
        assert_eq!(
            rows,
            [
                "docs sweep · Unknown harness",
                "ledger sweep · Codex · current",
                "glossary rework · Codex",
                "release notes · Codex",
            ]
        );
        let at = keys.iter().position(|k| {
            world
                .screen()
                .find(Target::key(k.clone()))
                .is_some_and(|n| n.is("selected"))
        });
        assert_eq!(
            world.screen().active_option().and_then(|n| n.key),
            at.map(|i| keys[i].clone()),
            "the chain names its picked agent to a screen reader"
        );
        at
    };
    world.gesture(|app| app.click(Target::key("tile.a.role")));
    assert_eq!(picked(&world), Some(1));
    key(&mut world, Key::Down);
    assert_eq!(picked(&world), Some(2));
    key(&mut world, Key::End);
    assert_eq!(picked(&world), Some(3));
    key(&mut world, Key::Home);
    assert_eq!(picked(&world), Some(0));
    key(&mut world, Key::Up);
    assert_eq!(picked(&world), Some(0));
    key(&mut world, Key::Down);
    key(&mut world, Key::Down);
    key(&mut world, Key::Enter);
    assert_eq!(chain(&world), None);
    let shown = world.daemon.sent_of("desktop_show_session");
    assert_eq!(
        shown.last().map(|r| r["session_id"].clone()),
        Some("s-delegate".into())
    );

    world.gesture(|app| app.click(Target::key("tile.a.role")));
    key(&mut world, Key::Escape);
    assert_eq!(chain(&world), None);
    rest(&mut world);
}

fn alder_sent(id: &str, label: &str) -> Session {
    Session {
        dispatcher: Some(ActorView {
            name: "Alder".into(),
            r#ref: "member:alder".into(),
        }),
        ..delegate_of(id, label, "gone")
    }
}

#[test]
fn a_chain_whose_first_dispatcher_attn_cannot_show_names_it_above_the_agents() {
    let mut world = start_with(vec![
        Session {
            dispatcher: Some(ActorView {
                name: "Chief".into(),
                r#ref: "member:chief".into(),
            }),
            ..session("a", "ledger sweep", None)
        },
        alder_sent("b", "docs"),
        alder_sent("sibling", "release notes"),
    ]);
    world.gesture(|app| app.click(Target::key("tile.a.role")));
    assert!(
        texts(&world, "tile.a.role.popover")
            .contains(&"Started by Chief, which attn cannot show.".into())
    );
    key(&mut world, Key::Escape);

    world.gesture(|app| app.click(Target::key("tile.b.role")));
    assert!(
        texts(&world, "tile.b.role.popover")
            .contains(&"Started by Alder, which attn cannot show.".into())
    );
    assert!(
        !chain(&world)
            .into_iter()
            .flatten()
            .any(|row| row.contains("Alder")),
        "a dispatcher that has ended is text, not a row to open"
    );
    assert_eq!(
        chain(&world).expect("the chain is open"),
        ["docs · Codex · current", "release notes · Codex"],
        "the delegates of a dispatcher attn cannot show are the chain's first rows"
    );
    rest(&mut world);
}

#[test]
fn a_chain_of_one_agent_is_its_card_without_a_tree_and_return_opens_the_agent() {
    let card = |world: &World| {
        world
            .screen()
            .find(Target::role("dialog").name("Delegation chain"))
            .is_some()
    };
    for (dispatcher, said) in [
        (None, None),
        (
            Some(ActorView {
                name: "Alder".into(),
                r#ref: "member:alder".into(),
            }),
            Some("Started by Alder, which attn cannot show."),
        ),
    ] {
        let mut world = start_with(vec![
            Session {
                dispatcher,
                ..with_role("Builder", "builder", session("a", "ledger sweep", None))
            },
            session("b", "docs", None),
        ]);
        world.gesture(|app| app.click(Target::key("tile.a.role")));
        let surface = "tile.a.role.popover";
        assert!(card(&world), "a press pins the card");
        assert!(
            world
                .screen()
                .find(Target::role("tree").name("Agents in delegation chain"))
                .is_none(),
            "one agent has no tree to walk"
        );
        let words = texts(&world, surface);
        assert!(
            words.contains(&"ledger sweep".to_owned()),
            "{words:?} name the agent"
        );
        assert_eq!(
            words
                .iter()
                .find(|w| w.starts_with("Started by"))
                .map(String::as_str),
            said
        );
        assert!(
            words.contains(&"↵ open".to_owned()) && !words.iter().any(|w| w.contains("move")),
            "the foot names the key that opens the agent and none that moves: {words:?}"
        );
        key(&mut world, Key::Down);
        assert!(card(&world), "an arrow leaves the card open");
        key(&mut world, Key::Enter);
        assert!(!card(&world), "Enter closes it");
        let shown = world.daemon.sent_of("desktop_show_session");
        assert_eq!(
            shown.last().map(|r| r["session_id"].clone()),
            Some("s-a".into())
        );
        rest(&mut world);
    }
}

#[test]
fn a_chain_never_loops_around_a_dispatch_cycle() {
    let mut world = start_with(vec![
        delegate_of("a", "first", "b"),
        delegate_of("b", "second", "a"),
    ]);
    world.gesture(|app| app.click(Target::key("tile.a.role")));
    let mut rows = chain(&world).expect("the chain is open");
    rows.sort();
    assert_eq!(rows, ["first · Codex · current", "second · Codex"]);
    rest(&mut world);
}

#[test]
fn a_chain_walks_the_whole_tree_from_its_root_with_each_agents_depth() {
    let mut world = start_with(vec![
        delegate_of("a", "grandchild", "child"),
        session("b", "unrelated", None),
        session("root", "root session", None),
        delegate_of("child", "child", "root"),
        delegate_of("peer", "peer", "root"),
    ]);
    assert!(world.screen().find(Target::key("tile.b.role")).is_none());
    world.gesture(|app| app.click(Target::key("tile.a.role")));
    assert_eq!(
        chain_levels(&world),
        [
            ("root session".to_owned(), 1),
            ("child".to_owned(), 2),
            ("grandchild".to_owned(), 3),
            ("peer".to_owned(), 2),
        ]
    );
    rest(&mut world);
}

fn session_actor(id: &str) -> ActorView {
    ActorView {
        name: format!("s-{id}"),
        r#ref: format!("session:s-{id}"),
    }
}

fn delegate_of_waiting_tender(id: &str, label: &str, tender: &str) -> Session {
    Session {
        dispatcher: Some(session_actor(tender)),
        ..delegate_of(id, label, tender)
    }
}

fn waiting(id: &str, tender: &str, label: &str, dispatcher: &str) -> Seed {
    let mut seed = super::garden::seed(id, "Publish the plugin SDK");
    seed.wait = Some(SeedWaitView {
        note: "Waits for the npm login\nthen publishes 0.4.0".into(),
        deadline: "2026-11-17T15:00:00Z".into(),
        set_at: "2026-11-17T09:00:00Z".into(),
        wakes: "closed_session".into(),
        tender: Some(WaitTender {
            session_id: format!("s-{tender}"),
            label: label.into(),
            agent: "claude".into(),
            dispatcher_session_id: Some(format!("s-{dispatcher}")),
            dispatcher: Some(session_actor(dispatcher)),
            ..WaitTender::default()
        }),
        ..SeedWaitView::default()
    });
    seed
}

#[test]
fn a_closed_waiting_agent_stays_under_its_dispatcher_in_the_chain_and_opens_its_seed() {
    let mut world = start_from(InitialStateMessage {
        desktops: Some(vec![desktop("a")]),
        sessions: Some(vec![
            session("a", "ledger sweep", None),
            session("b", "docs", None),
        ]),
        seeds: Some(vec![waiting(
            "s-publish",
            "gone",
            "Publish the plugin SDK",
            "a",
        )]),
        ..InitialStateMessage::new()
    });
    assert_eq!(
        role_button(&world),
        Some("Show delegation chain for ledger sweep".into()),
        "a dispatcher whose only delegate waits keeps its chain"
    );
    assert_eq!(
        chip(&world, "sidebar.session.s-a").as_deref(),
        Some("Show delegation chain for ledger sweep")
    );
    assert!(world.screen().find(Target::key("tile.b.role")).is_none());

    world.gesture(|app| app.click(Target::key("tile.a.role")));
    assert_eq!(
        chain(&world).expect("a press pins the chain"),
        [
            "ledger sweep · Unknown harness · current",
            "Publish the plugin SDK · waiting · Waits for the npm login",
        ]
    );
    assert_eq!(
        chain_levels(&world),
        [
            ("ledger sweep".to_owned(), 1),
            ("Publish the plugin SDK".to_owned(), 2)
        ]
    );
    rest(&mut world);
    assert!(
        chain(&world).is_some(),
        "the open card with its dormant row rests"
    );

    key(&mut world, Key::Down);
    key(&mut world, Key::Enter);
    assert_eq!(chain(&world), None);
    let opened = world.daemon.sent_of("open_seed");
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0]["seed_id"], "s-publish");
    assert_eq!(opened[0]["session_id"], "s-a");
    assert!(world.daemon.sent_of("desktop_show_session").is_empty());
    rest(&mut world);
}

#[test]
fn a_dormant_row_says_when_its_wake_is_at_risk_and_its_card_says_until_when_it_waits() {
    let mut at_risk = waiting("s-publish", "gone", "Publish the plugin SDK", "a");
    if let Some(wait) = at_risk.wait.as_mut() {
        wait.check = Some(WakeCheck {
            state: "at_risk".into(),
            reason: Some("the original directory no longer exists".into()),
        });
    }
    let mut world = start_from(InitialStateMessage {
        desktops: Some(vec![desktop("a")]),
        sessions: Some(vec![session("a", "ledger sweep", None)]),
        seeds: Some(vec![at_risk]),
        ..InitialStateMessage::new()
    });
    world.gesture(|app| app.click(Target::key("tile.a.role")));
    assert_eq!(
        chain(&world).expect("a press pins the chain"),
        [
            "ledger sweep · Unknown harness · current",
            "Publish the plugin SDK · wake at risk · Waits for the npm login",
        ]
    );
    key(&mut world, Key::Down);
    let at = rune::time::LocalTime::at(1794927600000);
    let until = format!("{}:{:02}", at.hour, at.minute);
    assert!(
        world
            .screen()
            .descendants(Target::role("dialog").name("Delegation chain"))
            .iter()
            .filter_map(|n| n.name.as_deref())
            .any(|name| name.starts_with("waiting until ") && name.ends_with(&until)),
        "the dormant agent's card says it waits until {until}:\n{}",
        world.screen()
    );
    rest(&mut world);
}

#[test]
fn a_live_delegate_of_a_waiting_agent_finds_its_chain_through_the_dormant_row() {
    let mut world = start_from(InitialStateMessage {
        desktops: Some(vec![desktop("a")]),
        sessions: Some(vec![
            delegate_of_waiting_tender("a", "release notes", "gone"),
            session("b", "docs", None),
            session("root", "root session", None),
        ]),
        seeds: Some(vec![waiting(
            "s-publish",
            "gone",
            "Publish the plugin SDK",
            "root",
        )]),
        ..InitialStateMessage::new()
    });
    world.gesture(|app| app.click(Target::key("tile.a.role")));
    assert_eq!(
        chain_levels(&world),
        [
            ("root session".to_owned(), 1),
            ("Publish the plugin SDK".to_owned(), 2),
            ("release notes".to_owned(), 3),
        ]
    );
    rest(&mut world);
}

#[test]
fn at_the_smallest_window_with_large_text_pinned_details_keep_every_pull_request_whole_and_pressable()
 {
    const LONG: &str =
        "-build-and-release-platform-本番の権限を移行する作業ツリー-tokyo-region-primary";
    let titled = |number, state: &str, title: &str| SessionPullRequest {
        title: Some(format!("{title}{LONG}")),
        status_fetched_at: Some("2026-08-30T12:05:00Z".into()),
        ci_status: Some("pending".into()),
        review_status: Some("pending".into()),
        mergeable_state: Some("clean".into()),
        ..pull_request(number, state, "2026-08-30T12:00:00Z")
    };
    let mut world = start_sized_from(
        InitialStateMessage {
            desktops: Some(vec![desktop("a")]),
            sessions: Some(vec![
                with_pull_requests(vec![
                    titled(
                        812,
                        "open",
                        "Chrome: the overview, the shelf, the peek and the seed chips",
                    ),
                    titled(790, "merged", "Header pieces measure what they draw"),
                ]),
                session("b", "docs", None),
            ]),
            settings: Some([("uiScale".to_owned(), "1.5".to_owned())].into()),
            ..InitialStateMessage::new()
        },
        (800.0, 600.0),
    );
    world.gesture(|app| app.click(Target::key("tile.a.details")));
    world.settle();
    for key in [
        "tile.a.details.popover.pr.1",
        "tile.a.details.popover.actions",
    ] {
        let elements = world.runtime().elements();
        let shown = elements
            .iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is drawn"));
        assert!(
            shown.visible[3] >= shown.rect[3] - 0.5,
            "{key} shows {} of its {} points",
            shown.visible[3],
            shown.rect[3]
        );
    }
    let [x, y, w, h] = world
        .runtime()
        .presented("tile.a.details.popover.pr.1")
        .unwrap()
        .0;
    world.gesture(|app| app.click_at((x + w / 2.0, y + h / 2.0)));
    assert_eq!(
        world.opened_links(),
        ["https://github.com/victorarias/attn/pull/790"]
    );
}

#[test]
fn the_details_of_a_pull_request_say_its_checks_review_and_merge_then_what_stands_in_the_way() {
    let fetched =
        |pr: SessionPullRequest, checks: &str, review: &str, merge: &str| SessionPullRequest {
            status_fetched_at: Some("2026-08-30T12:05:00Z".into()),
            ci_status: Some(checks.into()),
            review_status: Some(review.into()),
            mergeable_state: Some(merge.into()),
            ..pr
        };
    let failing = fetched(
        pull_request(71, "open", "2026-08-30T12:00:00Z"),
        "failure",
        "pending",
        "clean",
    );
    let watched = SessionPullRequest {
        watching: Some(true),
        watch_mode: Some("formal-review".into()),
        watch_reviewer: Some("octo".into()),
        readiness_state: Some("blocked".into()),
        readiness_reason: Some("merge_conflict".into()),
        watch_health: Some("delayed".into()),
        watch_error: Some("GitHub rate limit reached".into()),
        ..fetched(
            pull_request(72, "open", "2026-08-29T12:00:00Z"),
            "failure",
            "changes_requested",
            "dirty",
        )
    };
    let behind = fetched(
        pull_request(70, "open", "2026-08-28T12:00:00Z"),
        "none",
        "approved",
        "behind",
    );
    let merged = fetched(
        pull_request(60, "merged", "2026-08-01T12:00:00Z"),
        "success",
        "approved",
        "clean",
    );
    let mut world = start(
        with_pull_requests(vec![merged, behind, watched, failing]),
        session("b", "docs", None),
    );
    world.gesture(|app| app.click(Target::key("tile.a.details")));
    let picked = |world: &World| texts(world, "tile.a.details.popover.picked");
    let gate_tooltip = |world: &mut World, gate: usize, expected: &str| {
        rest_on(world, &format!("tile.a.details.popover.gates.{gate}"));
        world.advance(Duration::from_secs(1));
        assert_eq!(
            world.runtime().help_tooltip().map(|(text, _)| text),
            Some(expected)
        );
        rest_on(world, "tile.a.details.popover.title");
    };
    assert_eq!(
        picked(&world),
        [
            "victorarias/attn#71",
            "74d ago",
            "Change 71",
            "Checks failed",
            "Review waiting on a reviewer",
            "Merge no conflicts",
            "Checks failed",
        ],
        "an unwatched pull request's verdict is the first thing in its way"
    );
    gate_tooltip(&mut world, 1, "Review waiting on a reviewer");
    key(&mut world, Key::Down);
    assert_eq!(
        picked(&world),
        [
            "victorarias/attn#72",
            "75d ago",
            "Change 72",
            "Checks failed",
            "Review changes requested",
            "Merge conflicts",
            "Blocked",
            "It has merge conflicts",
            "Watch delayed: GitHub rate limit reached",
        ],
        "a watched pull request's verdict is its watch's"
    );
    gate_tooltip(&mut world, 0, "Checks failed");
    gate_tooltip(&mut world, 1, "Review changes requested");
    gate_tooltip(&mut world, 2, "Merge conflicts");
    key(&mut world, Key::Down);
    assert_eq!(
        picked(&world),
        [
            "victorarias/attn#70",
            "76d ago",
            "Change 70",
            "Checks none reported",
            "Review approved",
            "Merge behind the base",
            "Approved",
            "Its branch is behind the base",
        ],
        "an approved pull request is not ready to merge while its branch is behind the base"
    );
    key(&mut world, Key::Down);
    assert_eq!(
        picked(&world),
        ["victorarias/attn#60", "103d ago", "Change 60", "Merged"],
        "a merged pull request has no checks, review or merge left to show"
    );
    rest(&mut world);
}

fn focused(world: &World) -> Option<String> {
    world
        .screen()
        .all(Target::role("button"))
        .into_iter()
        .chain(world.screen().all(Target::role("dialog")))
        .find(|n| n.is("focused"))
        .and_then(|n| n.key)
}

#[test]
fn the_command_palette_pins_the_delegation_chain_of_the_agent_on_screen() {
    let mut world = start_with(vec![
        delegate_of("a", "ledger sweep", "dispatcher"),
        session("b", "docs", None),
        session("dispatcher", "docs sweep", None),
    ]);
    run_command(&mut world, "delegation chain");
    assert_eq!(
        chain(&world).expect("the command pins the chain"),
        [
            "docs sweep · Unknown harness",
            "ledger sweep · Codex · current"
        ]
    );
    assert_eq!(focused(&world).as_deref(), Some("tile.a.role.popover"));
    key(&mut world, Key::Up);
    key(&mut world, Key::Enter);
    let shown = world.daemon.sent_of("desktop_show_session");
    assert_eq!(
        shown.last().map(|r| r["session_id"].clone()),
        Some("s-dispatcher".into())
    );
    rest(&mut world);
}

fn picked_agent(world: &World, surface: &str) -> Option<usize> {
    let rows = chain(world)?.len();
    (0..rows).find(|i| {
        world
            .screen()
            .find(Target::key(format!("{surface}.agent.{i}")))
            .is_some_and(|n| n.is("selected"))
    })
}

#[test]
fn the_side_arrows_step_a_pinned_chain_to_the_picked_agents_dispatcher_and_first_delegate() {
    let mut world = start_with(vec![
        delegate_of("a", "ledger sweep", "dispatcher"),
        session("b", "docs", None),
        session("dispatcher", "docs sweep", None),
        delegate_of("delegate", "glossary rework", "a"),
        delegate_of("sibling", "release notes", "dispatcher"),
    ]);
    world.gesture(|app| app.click(Target::key("tile.a.role")));
    let surface = "tile.a.role.popover";
    assert_eq!(picked_agent(&world, surface), Some(1));
    for (pressed, lands) in [
        (Key::Left, 0),
        (Key::Left, 0),
        (Key::Right, 1),
        (Key::Right, 2),
        (Key::Right, 2),
        (Key::Left, 1),
        (Key::End, 3),
        (Key::Left, 0),
    ] {
        key(&mut world, pressed.clone());
        assert_eq!(
            picked_agent(&world, surface),
            Some(lands),
            "after {pressed:?}"
        );
    }
    rest(&mut world);
}

#[test]
fn a_pinned_chain_opens_the_picked_agents_seed_pull_request_and_ask_by_letter_and_a_hovered_one_leaves_letters_to_the_terminal()
 {
    let pr = pull_request(71, "open", "2026-08-30T12:00:00Z");
    let mut world = start_from(InitialStateMessage {
        desktops: Some(vec![desktop("a")]),
        sessions: Some(vec![
            Session {
                seed_id: Some("s-ledger".into()),
                pull_requests: Some(vec![pr.clone()]),
                ..delegate_of("a", "ledger sweep", "dispatcher")
            },
            session("b", "docs", None),
            session("dispatcher", "docs sweep", None),
        ]),
        seeds: Some(vec![super::garden::seed("s-ledger", "Sweep the ledger")]),
        asks: Some(vec![super::asks::ask(
            "a-cache",
            "s-a",
            "Cache store",
            5,
            vec![],
        )]),
        ..InitialStateMessage::new()
    });
    let letter = |world: &mut World, c: &str| key(world, Key::Text(c.into()));

    let typed = world.daemon.sent_of("pty_input").len();
    rest_on(&mut world, "sidebar.session.s-a");
    assert!(
        chain(&world).is_some(),
        "resting on the row shows its chain"
    );
    letter(&mut world, "s");
    assert!(
        world.daemon.sent_of("open_seed").is_empty(),
        "a chain shown by hover leaves letters alone"
    );
    assert_eq!(world.daemon.sent_of("pty_input").len(), typed + 1);
    rest_on(&mut world, "tile.b");
    world.advance(Duration::from_secs(1));

    world.gesture(|app| app.click(Target::key("tile.a.role")));
    for (go, said) in [
        ("s", "Open seed Sweep the ledger"),
        ("p", "Open pull request attn#71 on GitHub, open"),
        ("a", "Answer ask: Cache store"),
    ] {
        assert_eq!(
            world
                .screen()
                .find(Target::key(format!("tile.a.role.popover.picked.{go}")))
                .and_then(|n| n.name)
                .as_deref(),
            Some(said)
        );
    }
    letter(&mut world, "s");
    assert_eq!(chain(&world), None);
    let opened = world.daemon.sent_of("open_seed");
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0]["seed_id"], "s-ledger");
    assert_eq!(opened[0]["session_id"], "s-a");

    world.gesture(|app| app.click(Target::key("tile.a.role")));
    letter(&mut world, "p");
    assert_eq!(chain(&world), None);
    assert_eq!(world.opened_links(), [pr.url.as_str()]);

    world.gesture(|app| app.click(Target::key("tile.a.role")));
    letter(&mut world, "a");
    assert_eq!(chain(&world), None);
    assert_eq!(
        world
            .screen()
            .find(Target::key("asks.ask"))
            .and_then(|n| n.name)
            .as_deref(),
        Some("Cache store")
    );
}

#[test]
fn a_chain_marks_what_each_agent_needs_from_the_user_counts_them_and_folds_the_name_a_delegate_shares_with_its_dispatcher()
 {
    let mut world = start_from(InitialStateMessage {
        desktops: Some(vec![desktop("a")]),
        sessions: Some(vec![
            session("a", "attn--sweep", None),
            session("b", "docs", None),
            Session {
                turn_owed: Some(true),
                ..delegate_of("terms", "attn--sweep-terms", "a")
            },
            Session {
                state: "pending_approval".into(),
                ..delegate_of("links", "attn--sweep-links", "a")
            },
            delegate_of("dup", "attn--sweep (2)", "a"),
            delegate_of("notes", "release notes", "a"),
        ]),
        asks: Some(vec![
            super::asks::ask("a-1", "s-notes", "Cache store", 5, vec![]),
            super::asks::ask("a-2", "s-notes", "Release day", 4, vec![]),
        ]),
        ..InitialStateMessage::new()
    });
    world.gesture(|app| app.click(Target::key("tile.a.role")));
    let surface = "tile.a.role.popover";
    assert_eq!(
        chain(&world).expect("a press pins the chain"),
        [
            "attn--sweep · Unknown harness · current",
            "attn--sweep-terms · Codex",
            "attn--sweep-links · Codex",
            "attn--sweep (2) · Codex",
            "release notes · Codex",
        ],
        "a screen reader hears each whole name"
    );
    let named =
        |world: &World, key: String| world.screen().find(Target::key(key)).and_then(|n| n.name);
    assert_eq!(
        named(&world, format!("{surface}.needs")).as_deref(),
        Some("3 need you")
    );
    for (i, shown, needs) in [
        (1, "-terms", Some("waiting for you")),
        (2, "-links", Some("wants approval")),
        (3, "attn--sweep (2)", None),
        (4, "release notes", Some("2 asks")),
    ] {
        let said = texts(&world, &format!("{surface}.agent.{i}"));
        assert!(said.iter().any(|s| s == shown), "{shown:?} in {said:?}");
        assert_eq!(
            named(&world, format!("{surface}.agent.{i}.needs")).as_deref(),
            needs
        );
    }
    assert_eq!(
        named(&world, format!("{surface}.picked.name")).as_deref(),
        Some("attn--sweep")
    );
    key(&mut world, Key::Down);
    assert_eq!(
        named(&world, format!("{surface}.picked.name")).as_deref(),
        Some("attn--sweep-terms"),
        "the picked agent's details name it whole where its row folds it"
    );
    rest(&mut world);
}

#[test]
fn a_chain_taller_than_the_window_fits_it_and_scrolls_to_the_agent_it_picks() {
    let mut sessions = vec![
        delegate_of("a", "ledger sweep", "d59"),
        session("b", "docs", None),
        session("root", "root session", None),
    ];
    sessions
        .extend((0..60).map(|i| delegate_of(&format!("d{i}"), &format!("delegate {i}"), "root")));
    let mut world = start_with(sessions);
    world.gesture(|app| app.click(Target::key("tile.a.role")));
    world.settle();
    let drawn = |world: &World, key: &str| {
        world
            .runtime()
            .presented(key)
            .unwrap_or_else(|| panic!("{key} is drawn"))
            .0
    };
    let [_, card_y, _, card_h] = drawn(&world, "tile.a.role.popover");
    assert!(
        card_y >= 0.0 && card_y + card_h <= SIZE.1,
        "the card fits the window: {card_y} + {card_h}"
    );
    let shows = |world: &World, row: usize| {
        let [_, top, _, h] = drawn(world, "tile.a.role.popover.body");
        let [_, y, _, rh] = drawn(world, &format!("tile.a.role.popover.agent.{row}"));
        y >= top - 0.5 && y + rh <= top + h + 0.5
    };
    let current = 61;
    assert_eq!(chain_levels(&world)[current].0, "ledger sweep");
    assert!(
        shows(&world, current),
        "the chain opens scrolled to its agent"
    );
    assert!(!shows(&world, 0), "the root is out of view");

    let resting = middle(&world, "tile.a.role.popover.agent.58");
    world.gesture(|app| app.move_to(resting));
    let picked = |world: &World| {
        (0..62).find(|i| {
            world
                .screen()
                .find(Target::key(format!("tile.a.role.popover.agent.{i}")))
                .is_some_and(|n| n.is("selected"))
        })
    };
    assert_eq!(
        picked(&world),
        Some(58),
        "moving the pointer picks the row under it"
    );

    key(&mut world, Key::Home);
    world.settle();
    assert!(shows(&world, 0), "Home brings the root into view");
    assert_eq!(
        picked(&world),
        Some(0),
        "the row the scroll brings under the still pointer leaves the pick to the keys"
    );
    key(&mut world, Key::End);
    world.settle();
    assert!(shows(&world, current), "End brings the last agent back");
    rest(&mut world);
}

#[test]
fn a_header_without_a_label_goes_by_its_harness() {
    let mut world = start(
        Session {
            agent: "claude".into(),
            ..session("a", "ledger sweep", None)
        },
        session("b", "docs", None),
    );
    changes(
        &mut world,
        Session {
            agent: "claude".into(),
            ..session("a", "", None)
        },
    );
    let rename = world.screen().get(Target::key("tile.a.rename"));
    assert_eq!(rename.name.as_deref(), Some("Rename session Claude Code"));
    rest(&mut world);
}

#[test]
fn renaming_from_the_header_sends_nothing_for_the_same_name_or_escape_and_refuses_an_empty_one() {
    let mut world = start(
        Session {
            agent: "claude".into(),
            ..session("a", "ledger sweep", None)
        },
        session("b", "docs", None),
    );
    let dialog = |world: &World| {
        world
            .screen()
            .find(Target::role("dialog").name("Rename session"))
            .is_some()
    };
    world.gesture(|app| app.click(Target::key("tile.a.rename")));
    key(&mut world, Key::Enter);
    assert!(!dialog(&world), "the same name only closes");

    world.gesture(|app| app.click(Target::key("tile.a.rename")));
    key(&mut world, Key::Escape);
    assert!(!dialog(&world));

    world.gesture(|app| app.click(Target::key("tile.a.rename")));
    world.gesture(|app| app.type_text("   "));
    key(&mut world, Key::Enter);
    assert_eq!(
        world
            .screen()
            .find(Target::key("session.rename.refused"))
            .and_then(|n| n.name)
            .as_deref(),
        Some("An agent name cannot be empty; only shell terminals have automatic titles")
    );
    assert!(world.daemon.sent_of("rename_session").is_empty());
    rest(&mut world);
}

#[test]
fn renaming_from_the_palette_opens_the_field_at_the_agents_terminal_under_its_header_and_from_the_header_under_the_pencil()
 {
    let mut world = start(
        session("a", "ledger sweep", None),
        session("b", "docs", None),
    );
    run_command(&mut world, "rename");
    let [hx, hy, _, hh] = world.rect("tile.a.header");
    let [rx, ry, _, _] = world.rect("session.rename");
    assert_eq!((rx, ry), (hx, hy + hh));
    key(&mut world, Key::Escape);

    world.gesture(|app| app.click(Target::key("tile.a.rename")));
    let [px, py, pw, ph] = world.rect("tile.a.rename");
    let [rx, ry, rw, _] = world.rect("session.rename");
    assert_eq!((rx + rw, ry), (px + pw, py + ph + 4.0));
    key(&mut world, Key::Escape);
    rest(&mut world);
}

#[test]
fn a_header_warns_while_another_terminal_has_its_conversation_open_naming_where_until_it_closes() {
    let reviews = Desktop {
        id: "work/desktop_2".into(),
        name: "Reviews".into(),
        shortcut_slot: Some(2),
        order_key: "2".into(),
        tree_json: pane("peer").to_string(),
        active_pane_id: "peer".into(),
        panes: vec![DesktopPane {
            desktop_id: "work/desktop_2".into(),
            ..agent_pane("peer")
        }],
        ..desktop("a")
    };
    let mut world = start_on(
        vec![
            Session {
                conversation_shared_with: Some(vec!["s-peer".into()]),
                ..session("a", "ledger sweep", None)
            },
            session("b", "docs", None),
            Session {
                conversation_shared_with: Some(vec!["s-a".into()]),
                ..session("peer", "ledger sweep, again", None)
            },
        ],
        vec![desktop("a"), reviews],
    );
    let notice = |world: &World| {
        world
            .screen()
            .find(Target::key("session.s-a.shared-conversation"))
            .map(|notice| notice.name.unwrap_or_default())
    };
    assert_eq!(
        notice(&world).expect("the notice is up"),
        "This conversation is also open in “ledger sweep, again” on Reviews. Two agent processes on one conversation split its history. Close one of them."
    );
    assert!(
        world
            .screen()
            .find(Target::key("session.s-b.shared-conversation"))
            .is_none()
    );

    changes(&mut world, session("a", "ledger sweep", None));
    assert_eq!(notice(&world), None);
    rest(&mut world);
}

fn studio(name: &str) -> OutpostInfo {
    OutpostInfo {
        id: "studio-id".into(),
        name: name.into(),
        destination: "studio:2200".into(),
        state: "connected".into(),
        reach: "reachable".into(),
        state_since: "2026-10-18T18:00:00Z".into(),
        ..OutpostInfo::default()
    }
}

fn outposts(world: &mut World, outposts: Vec<OutpostInfo>) {
    world.daemon.emit(OutpostsUpdatedMessage {
        outposts,
        ..OutpostsUpdatedMessage::new()
    });
    world.settle();
}

fn host_mark(world: &World, leaf: &str) -> Option<String> {
    let key = format!("tile.{leaf}.host");
    world.screen().find(Target::key(&key))?;
    Some(texts(world, &key).join(""))
}

#[test]
fn a_remote_tile_names_its_outpost_only_in_its_header_and_its_split_opens_on_that_outpost() {
    let remote = Session {
        agent: "shell".into(),
        host: Some("studio-id".into()),
        ..session("a", "Remote", None)
    };
    let mut world = start_from(InitialStateMessage {
        desktops: Some(vec![desktop("a")]),
        sessions: Some(vec![remote, session("b", "Local", None)]),
        outposts: Some(vec![studio("studio")]),
        ..InitialStateMessage::new()
    });

    assert_eq!(host_mark(&world, "a").as_deref(), Some("studio"));
    assert_eq!(
        host_mark(&world, "b"),
        None,
        "a local tile names no machine"
    );
    let row = texts(&world, "sidebar.session.s-a");
    assert!(row.iter().any(|t| t.contains("Remote")), "{row:?}");
    assert!(
        !row.iter().any(|t| t.contains("studio")),
        "the sidebar row leaves the machine to the header"
    );

    outposts(&mut world, vec![studio("Studio Mac")]);
    assert_eq!(host_mark(&world, "a").as_deref(), Some("Studio Mac"));
    outposts(&mut world, vec![]);
    assert_eq!(
        host_mark(&world, "a").as_deref(),
        Some("studio-id"),
        "a host no outpost row names goes by its id"
    );
    outposts(&mut world, vec![studio("studio")]);

    let split = match Keymap::from_setting(None, attn_testkit::platform())
        .binding(&Action::TerminalSplitVertical)
    {
        Some(Binding::Chord(chord)) => key_event(&chord),
        other => panic!("the split has no single chord: {other:?}"),
    };
    world.gesture(|app| app.key(split));
    let spawned = world.daemon.sent_of("spawn_session");
    assert_eq!(spawned.len(), 1);
    assert_eq!(spawned[0]["host"], "studio-id");
    assert_eq!(spawned[0]["cwd"], "/work/a");
    assert_eq!(spawned[0]["agent"], "shell");
}

/// A desktop that shows tile `a` alone, as wide as the window leaves it.
fn alone() -> Desktop {
    Desktop {
        tree_json: pane("a").to_string(),
        panes: vec![agent_pane("a")],
        ..desktop("a")
    }
}

#[derive(Debug, PartialEq)]
struct Fitted {
    role: Option<bool>,
    host: Option<String>,
    usage: bool,
    provenance: Option<bool>,
    id: bool,
}

fn fitted(world: &World) -> Fitted {
    let shown = |key: &str| world.screen().find(Target::key(key)).is_some();
    Fitted {
        role: shown("tile.a.role").then(|| world.runtime().presented("tile.a.role.name").is_some()),
        host: shown("tile.a.host").then(|| texts(world, "tile.a.host").join("")),
        usage: shown("tile.a.usage"),
        provenance: shown("tile.a.provenance").then(|| {
            texts(world, "tile.a.provenance")
                .iter()
                .any(|t| t == "⎇ PR")
        }),
        id: shown("tile.a.id"),
    }
}

fn overflow(world: &World) -> Option<String> {
    let rect = |key: &str| world.runtime().presented(key).map(|(r, ..)| r);
    let [x, _, w, _] = rect("tile.a.subline")?;
    let inner = x + w - SUBLINE_END;
    ["role", "host", "usage", "provenance", "id"]
        .into_iter()
        .filter_map(|piece| Some((piece, rect(&format!("tile.a.{piece}"))?)))
        .find(|(_, [px, _, pw, _])| px + pw > inner + 0.5)
        .map(|(piece, [px, _, pw, _])| format!("{piece} ends at {} past {inner}", px + pw))
}

#[test]
fn a_narrowing_header_shrinks_then_hides_its_pieces_in_order_and_never_runs_past_its_tile() {
    let builder = Session {
        host: Some("gpu-box-2".into()),
        delegation_role: Some(SessionDelegationRole {
            builtin: Some("builder".into()),
            name: "Builder".into(),
            ..SessionDelegationRole::default()
        }),
        usage: Some(priced(2.61)),
        ..with_pull_requests(vec![pull_request(71, "open", "2026-08-30T12:00:00Z")])
    };
    let mut world = start_from(InitialStateMessage {
        desktops: Some(vec![alone()]),
        sessions: Some(vec![builder]),
        outposts: Some(vec![OutpostInfo {
            id: "gpu-box-2".into(),
            ..studio("gpu-box-2")
        }]),
        ..InitialStateMessage::new()
    });

    let mut steps: Vec<Fitted> = Vec::new();
    for width in (40..=1200).rev().step_by(2) {
        world.resize((width as f32, SIZE.1));
        if let Some(why) = overflow(&world) {
            panic!("at {width}: {why}");
        }
        let now = fitted(&world);
        if steps.last() != Some(&now) {
            steps.push(now);
        }
    }
    let at = |role, host: Option<&str>, usage, provenance, id| Fitted {
        role,
        host: host.map(str::to_owned),
        usage,
        provenance,
        id,
    };
    assert_eq!(
        steps,
        [
            at(Some(true), Some("gpu-box-2"), true, Some(true), true),
            at(Some(true), Some("gpu-box-2"), false, Some(true), true),
            at(Some(true), Some("gpu-box-2"), false, Some(true), false),
            at(Some(true), Some("gpu-box-2"), false, Some(false), false),
            at(Some(true), Some("gb2"), false, Some(false), false),
            at(Some(false), Some("gb2"), false, Some(false), false),
            at(Some(false), Some("gb2"), false, None, false),
            at(None, Some("gb2"), false, None, false),
            at(None, None, false, None, false),
        ]
    );

    world.resize((1200.0, SIZE.1));
    assert_eq!(
        fitted(&world),
        at(Some(true), Some("gpu-box-2"), true, Some(true), true),
        "widening brings every piece back in full"
    );
}

#[test]
fn a_pinned_usage_keeps_its_badge_in_a_header_too_narrow_for_it() {
    let mut titled = pull_request(71, "open", "2026-08-30T12:00:00Z");
    titled.title = Some("Move the whole release pipeline onto the native app".into());
    let busy = Session {
        usage: Some(priced(0.42)),
        ..with_pull_requests(vec![titled])
    };
    let mut world = start_on(vec![busy], vec![alone()]);
    let badge_drawn = |world: &World| world.runtime().presented("tile.a.usage").is_some();
    world.gesture(|app| app.click(Target::key("tile.a.usage")));
    world.resize((300.0, SIZE.1));
    assert!(breakdown(&world, "a").is_some());
    assert!(
        badge_drawn(&world),
        "the badge the breakdown hangs from stays"
    );
    key(&mut world, Key::Escape);
    assert!(
        !badge_drawn(&world),
        "once it closes, the badge gives up its room"
    );
    rest(&mut world);
}

#[test]
fn a_press_hands_the_open_popover_between_the_delegation_chain_and_the_pull_request_details() {
    let mut world = start_with(vec![
        with_pull_requests(vec![pull_request(71, "open", "2026-08-30T12:00:00Z")]),
        session("b", "docs", None),
        delegate_of("delegate", "glossary rework", "a"),
    ]);

    let (role, entry) = (
        middle(&world, "tile.a.role"),
        middle(&world, "tile.a.details"),
    );
    world.gesture(|app| app.click_at(role));
    world.gesture(|app| app.move_to(entry));
    rest(&mut world);
    assert!(
        chain(&world).is_some(),
        "resting on the details leaves the pinned chain up"
    );
    assert_eq!(details(&world), None);

    world.gesture(|app| app.click_at(entry));
    assert_eq!(chain(&world), None);
    assert!(
        details(&world).is_some(),
        "the press on the details took over"
    );

    world.gesture(|app| app.click_at(role));
    assert_eq!(details(&world), None);
    assert!(
        chain(&world).is_some(),
        "the press on the role took it back"
    );
    rest(&mut world);
}

#[test]
fn a_press_on_a_control_in_an_inactive_agents_tile_gives_its_terminal_the_keyboard_and_still_acts()
{
    let mut world = start(
        session("a", "ledger sweep", Some(priced(0.42))),
        session("b", "docs", Some(priced(0.10))),
    );

    world.gesture(|app| app.click(Target::key("tile.b.usage")));

    assert!(
        breakdown(&world, "b").is_some(),
        "the press still pins the breakdown"
    );
    let shown = world.daemon.sent_of("desktop_show_leaf");
    assert_eq!(shown.last().map(|s| s["leaf_id"].clone()), Some("b".into()));
    assert_eq!(
        world
            .automate("state", serde_json::json!({"of": "window"}))
            .unwrap()["keyboard"]["pane"],
        "b"
    );
    let focused = world.daemon.sent_of("terminal_focus");
    assert_eq!(focused.last().map(|r| r["id"].clone()), Some("r-b".into()));
}

fn with_role(name: &str, builtin: &str, session: Session) -> Session {
    Session {
        delegation_role: Some(SessionDelegationRole {
            name: name.into(),
            builtin: Some(builtin.into()),
            ..SessionDelegationRole::default()
        }),
        ..session
    }
}

fn closed_orchestrator(id: &str, label: &str, dispatcher: &str) -> ClosedDispatcher {
    ClosedDispatcher {
        entry: SessionLedgerEntry {
            id: format!("s-{id}"),
            label: label.into(),
            agent: "claude".into(),
            directory: format!("/work/{id}"),
            profile_id: "work".into(),
            closed_at: Some("2026-11-27T18:00:00Z".into()),
            ..SessionLedgerEntry::default()
        },
        delegation_role: Some(SessionDelegationRole {
            name: "Orchestrator".into(),
            builtin: Some("orchestrator".into()),
            ..SessionDelegationRole::default()
        }),
        dispatcher_session_id: Some(format!("s-{dispatcher}")),
        ..ClosedDispatcher::default()
    }
}

fn under_closed(id: &str, label: &str, closed: &ClosedDispatcher) -> Session {
    Session {
        closed_dispatchers: Some(vec![closed.clone()]),
        ..delegate_of(id, label, closed.entry.id.trim_start_matches("s-"))
    }
}

#[test]
fn a_closed_orchestrator_keeps_its_place_in_the_chain_from_below_and_above_and_return_resumes_it() {
    let sync = closed_orchestrator("sync", "sync plan", "b");
    let mut world = start_with(vec![
        with_role(
            "Reviewer",
            "reviewer",
            delegate_of("a", "push review", "push"),
        ),
        session("b", "notebook", None),
        under_closed("push", "sync push", &sync),
        under_closed("folders", "sync folders", &sync),
    ]);
    assert_eq!(
        world
            .screen()
            .find(Target::key("tile.b.role"))
            .and_then(|n| n.name),
        Some("Show delegation chain for notebook".into()),
        "the top of the chain keeps its chain through the closed orchestrator"
    );

    world.gesture(|app| app.click(Target::key("tile.a.role")));
    let levels = chain_levels(&world);
    assert_eq!(
        levels,
        [
            ("notebook".to_owned(), 1),
            ("sync plan".to_owned(), 2),
            ("sync push".to_owned(), 3),
            ("push review".to_owned(), 4),
            ("sync folders".to_owned(), 3),
        ],
        "the closed orchestrator holds its place between the top and its builders"
    );
    let rows = chain(&world).expect("the chain is open");
    assert!(
        rows[1].starts_with("sync plan · Orchestrator · closed"),
        "the closed orchestrator's row says it closed: {rows:?}"
    );

    key(&mut world, Key::Up);
    key(&mut world, Key::Up);
    let words = texts(&world, "tile.a.role.popover");
    assert!(
        words.contains(&"↵ resume".to_owned()),
        "return on the closed orchestrator resumes it: {words:?}"
    );
    key(&mut world, Key::Enter);
    let reopened = world.daemon.sent_of("session_reopen");
    assert_eq!(reopened.len(), 1);
    assert_eq!(reopened[0]["session_id"], "s-sync");
    rest(&mut world);
}

fn chip(world: &World, row: &str) -> Option<String> {
    world
        .screen()
        .find(Target::key(format!("{row}.chain")))?
        .name
}

#[test]
fn the_sidebar_marks_an_agent_with_a_role_and_leaves_an_unrelated_roleless_agent_unmarked() {
    let world = start_with(vec![
        with_role(
            "Orchestrator",
            "orchestrator",
            session("a", "Coordinate identity", None),
        ),
        session("b", "plain", None),
    ]);
    assert_eq!(
        chip(&world, "sidebar.session.s-a").as_deref(),
        Some("Orchestrator · Show delegation chain for Coordinate identity")
    );
    assert_eq!(chip(&world, "sidebar.session.s-b"), None);
}

#[test]
fn the_queue_offers_the_chain_on_a_dispatcher_because_of_the_delegates_it_sent() {
    let mut world = World::start_sized(
        Daemon::scripted().state(InitialStateMessage {
            selected_profile_id: Some("work".into()),
            profiles: Some(vec![profile()]),
            settings: Some([("queue_mode_enabled".to_owned(), "true".to_owned())].into()),
            desktops: Some(vec![desktop("a")]),
            sessions: Some(vec![
                session("a", "root session", None),
                delegate_of("b", "child", "a"),
                session("alone", "alone", None),
            ]),
            ..InitialStateMessage::new()
        }),
        SIZE,
    );
    world.gesture(|app| app.click(Target::key("queue.agents-toggle")));
    assert_eq!(
        chip(&world, "queue-settled.s-a").as_deref(),
        Some("Show delegation chain for root session")
    );
    assert_eq!(chip(&world, "queue-settled.s-alone"), None);
}

#[test]
fn a_sidebar_rows_chain_opens_beside_it_on_hover_stays_shut_under_a_still_pointer_and_pins_on_its_chip()
 {
    let mut world = start_with(vec![
        session("a", "root session", None),
        with_role(
            "Builder",
            "builder",
            delegate_of("b", "Build navigator", "a"),
        ),
    ]);
    rest_on(&mut world, "sidebar.session.s-b");
    assert_eq!(
        chain(&world).map(|rows| rows.len()),
        Some(2),
        "resting on the row shows its chain"
    );
    key(&mut world, Key::Escape);
    world.advance(Duration::from_millis(500));
    assert_eq!(
        chain(&world),
        None,
        "Escape under a still pointer keeps it shut"
    );

    rest_on(&mut world, "sidebar.session.s-b.chain");
    assert!(chain(&world).is_some(), "a moved pointer opens it again");
    rest_on(&mut world, "sidebar.session.s-b.chain.popover");
    world.advance(Duration::from_secs(1));
    assert!(
        chain(&world).is_some(),
        "the chain stays while the pointer is on it"
    );
    rest_on(&mut world, "tile.a");
    world.advance(Duration::from_secs(1));
    assert_eq!(chain(&world), None, "and goes once the pointer leaves it");

    let shown = world.daemon.sent_of("desktop_show_session").len();
    world.gesture(|app| app.click(Target::key("sidebar.session.s-b.chain")));
    assert!(chain(&world).is_some());
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("sidebar.session.s-b.chain.popover")
    );
    assert_eq!(
        world.daemon.sent_of("desktop_show_session").len(),
        shown,
        "a press on the chip opens no agent"
    );
    let pane = middle(&world, "tile.a");
    world.gesture(|app| app.click_at(pane));
    assert_eq!(chain(&world), None, "a press in a terminal pane closes it");
    rest(&mut world);
}

fn wheel_over(world: &mut World, key: &str) {
    let at = middle(world, key);
    world.gesture(|app| app.move_to(at));
    world.gesture(|app| {
        app.runtime
            .wheel_event(WheelEvent::new(0.0, -120.0).at(at.0, at.1))
    });
}

#[test]
fn a_pinned_chain_stays_open_under_a_wheel_inside_it_and_closes_when_the_user_wheels_the_sidebar() {
    let mut world = start_with(vec![
        session("a", "root session", None),
        with_role(
            "Builder",
            "builder",
            delegate_of("b", "Build navigator", "a"),
        ),
    ]);
    world.gesture(|app| app.click(Target::key("tile.b.role")));
    assert!(chain(&world).is_some(), "a press pins the chain");

    wheel_over(&mut world, "tile.b.role.popover.agents");
    assert!(
        chain(&world).is_some(),
        "the wheel inside the chain scrolls its agents and leaves it open"
    );

    wheel_over(&mut world, "sidebar.session.s-a");
    assert_eq!(chain(&world), None, "the wheel over the sidebar closes it");
    rest(&mut world);
}

fn shortcut(action: &Action) -> KeyEvent {
    match Keymap::from_setting(None, attn_testkit::platform()).binding(action) {
        Some(Binding::Chord(chord)) => key_event(&chord),
        other => panic!("{action:?} has no single chord: {other:?}"),
    }
}

fn shortcut_caps() -> String {
    let keymap = Keymap::from_setting(None, attn_testkit::platform());
    let keys = keymap.binding(&Action::SessionDetails).expect("a binding");
    keymap.keycaps(keys).join(" ")
}

fn details_shortcut(world: &mut World) {
    let ev = shortcut(&Action::SessionDetails);
    world.gesture(|app| app.key(ev));
}

fn typed_into(world: &World, runtime: &str) -> Vec<String> {
    world
        .daemon
        .sent_of("pty_input")
        .into_iter()
        .filter(|r| r["id"] == runtime)
        .map(|r| r["data"].as_str().unwrap_or_default().to_owned())
        .collect()
}

#[test]
fn a_chain_shown_by_hover_leaves_its_keys_to_the_terminal_until_the_shortcut_pins_it_on_the_agent_it_picks()
 {
    let mut world = start_with(vec![
        session("a", "root session", None),
        with_role(
            "Builder",
            "builder",
            delegate_of("b", "Build navigator", "a"),
        ),
    ]);
    let surface = "sidebar.session.s-b.chain.popover";
    let pane = middle(&world, "tile.a");
    world.gesture(|app| app.click_at(pane));
    rest_on(&mut world, "sidebar.session.s-b");
    assert_eq!(
        picked_agent(&world, surface),
        Some(1),
        "hover picks the agent of the row"
    );
    for pressed in [Key::Up, Key::Enter, Key::Home, Key::Tab] {
        key(&mut world, pressed);
    }
    assert_eq!(
        typed_into(&world, "r-a"),
        ["\u{1b}[A", "\r", "\u{1b}[H", "\t"],
        "the terminal hears every key"
    );
    assert_eq!(picked_agent(&world, surface), Some(1));
    assert!(world.daemon.sent_of("desktop_show_session").is_empty());

    rest_on(&mut world, &format!("{surface}.agent.0"));
    assert_eq!(picked_agent(&world, surface), Some(0));
    details_shortcut(&mut world);
    assert_eq!(
        focused(&world).as_deref(),
        Some(surface),
        "the shortcut gives the hovered chain the keyboard"
    );
    assert_eq!(picked_agent(&world, surface), Some(0), "and keeps its pick");
    key(&mut world, Key::Down);
    assert_eq!(picked_agent(&world, surface), Some(1));
    key(&mut world, Key::Up);
    key(&mut world, Key::Enter);
    assert_eq!(chain(&world), None, "Enter closes the chain");
    assert_eq!(
        world
            .daemon
            .sent_of("desktop_show_session")
            .last()
            .map(|r| r["session_id"].clone()),
        Some("s-a".into()),
        "and opens the picked agent"
    );
    assert_eq!(
        typed_into(&world, "r-a").len(),
        4,
        "the terminal hears none of the pinned chain's keys"
    );
    rest(&mut world);
}

#[test]
fn the_shortcut_opens_the_active_agents_chain_or_its_pull_requests_and_gives_the_keyboard_back_when_it_closes_them()
 {
    let pr = || Some(vec![pull_request(71, "open", "2026-08-30T12:00:00Z")]);
    let delegate = || delegate_of("delegate", "glossary rework", "a");
    for (what, agent, others, opens) in [
        (
            "a chain",
            session("a", "ledger sweep", None),
            vec![delegate()],
            Some("tile.a.role.popover"),
        ),
        (
            "a chain and a pull request",
            Session {
                pull_requests: pr(),
                ..session("a", "ledger sweep", None)
            },
            vec![delegate()],
            Some("tile.a.role.popover"),
        ),
        (
            "a pull request",
            Session {
                pull_requests: pr(),
                ..session("a", "ledger sweep", None)
            },
            vec![],
            Some("tile.a.details.popover"),
        ),
        ("neither", session("a", "ledger sweep", None), vec![], None),
    ] {
        let mut sessions = vec![agent, session("b", "docs", None)];
        sessions.extend(others);
        let mut world = start_with(sessions);
        details_shortcut(&mut world);
        let opened = focused(&world).filter(|key| key.ends_with(".popover"));
        assert_eq!(opened.as_deref(), opens, "{what}");
        assert!(typed_into(&world, "r-a").is_empty(), "{what}");
        if opens.is_some() {
            key(&mut world, Key::Text("x".into()));
            assert!(typed_into(&world, "r-a").is_empty(), "{what}");
            details_shortcut(&mut world);
        }
        assert_eq!(chain(&world), None, "{what}");
        assert_eq!(details(&world), None, "{what}");
        key(&mut world, Key::Text("y".into()));
        assert_eq!(typed_into(&world, "r-a"), ["y"], "{what}");
        rest(&mut world);
    }
}

#[test]
fn the_details_shortcut_leaves_ask_previews_transient_and_opens_the_active_agents_pull_requests() {
    let ask = "tile.a.ask.popover";
    let prs = "tile.a.details.popover";
    for has_pr in [false, true] {
        let mut world = start_from(InitialStateMessage {
            desktops: Some(vec![desktop("a")]),
            sessions: Some(vec![
                Session {
                    pull_requests: has_pr
                        .then(|| vec![pull_request(71, "open", "2026-08-30T12:00:00Z")]),
                    ..session("a", "ledger sweep", None)
                },
                session("b", "docs", None),
            ]),
            asks: Some(vec![super::asks::ask(
                "a-cache",
                "s-a",
                "Cache store",
                5,
                vec![super::asks::question(
                    "store",
                    "text",
                    "Which store should keep the cache?",
                    &[],
                )],
            )]),
            ..InitialStateMessage::new()
        });
        rest_on(&mut world, "tile.a.ask");
        world.advance(Duration::from_millis(160));
        world.screen().get(Target::key(ask));

        details_shortcut(&mut world);
        if has_pr {
            assert_eq!(focused(&world).as_deref(), Some(prs));
            assert!(world.screen().find(Target::key(ask)).is_none());
            details_shortcut(&mut world);
        } else {
            world.screen().get(Target::key(ask));
            rest_on(&mut world, "tile.b");
            world.advance(Duration::from_millis(240));
            assert!(world.screen().find(Target::key(ask)).is_none());
        }
        key(&mut world, Key::Text("x".into()));
        assert_eq!(typed_into(&world, "r-a"), ["x"]);
        rest(&mut world);
    }
}

#[test]
fn tab_in_a_pinned_popover_switches_between_the_agents_chain_and_its_pull_requests() {
    let mut world = start_with(vec![
        with_pull_requests(vec![pull_request(71, "open", "2026-08-30T12:00:00Z")]),
        session("b", "docs", None),
        delegate_of("delegate", "glossary rework", "a"),
    ]);
    let offers = |world: &World, surface: &str, hint: &str| {
        texts(world, surface).iter().any(|said| said == hint)
    };
    details_shortcut(&mut world);
    assert!(offers(&world, "tile.a.role.popover", "⇥ pull requests"));
    key(&mut world, Key::Tab);
    assert_eq!(chain(&world), None);
    assert_eq!(focused(&world).as_deref(), Some("tile.a.details.popover"));
    assert!(offers(&world, "tile.a.details.popover", "⇥ chain"));
    key(&mut world, Key::Tab);
    assert_eq!(details(&world), None);
    assert_eq!(focused(&world).as_deref(), Some("tile.a.role.popover"));
    assert!(typed_into(&world, "r-a").is_empty());
    key(&mut world, Key::Escape);

    world.gesture(|app| app.click(Target::key("sidebar.session.s-a.chain")));
    key(&mut world, Key::Tab);
    assert!(
        chain(&world).is_some(),
        "a row's chain has no other popover"
    );
    assert_eq!(details(&world), None);
    rest(&mut world);
}

#[test]
fn the_command_palette_pins_the_pull_requests_of_the_agent_on_screen() {
    let mut world = start(
        with_pull_requests(vec![pull_request(71, "open", "2026-08-30T12:00:00Z")]),
        session("b", "docs", None),
    );
    run_command(&mut world, "show pull requests");
    assert_eq!(focused(&world).as_deref(), Some("tile.a.details.popover"));
    rest(&mut world);
}

/// Whether the element keyed `key` is drawn with the accent around it.
pub(super) fn edged_in_accent(world: &World, key: &str) -> bool {
    let runtime = world.runtime();
    let t = attn_ui::colors::scheme_for(None).colors(true).ui;
    let accent = [t.accent.r, t.accent.g, t.accent.b].map(rune::theme::srgb_encode);
    let to_pixels = runtime.zoom() * runtime.window_scale();
    let rect = runtime
        .presented(key)
        .unwrap_or_else(|| panic!("{key} is drawn"))
        .0
        .map(|v| v * to_pixels);
    runtime.instances.iter().any(|i| {
        (0..4).all(|e| (i.rect[e] - rect[e]).abs() < 1.0)
            && i.params[0] > 0.0
            && (0..3).all(|c| (i.border[c] - accent[c]).abs() < 0.01)
    })
}

#[test]
fn an_open_chain_marks_the_agent_it_opened_from_and_the_one_it_picks_in_the_chain_and_in_the_sidebar()
 {
    let mut world = start_with(vec![
        session("a", "root session", None),
        delegate_of("b", "Build navigator", "a"),
    ]);
    let rows = ["sidebar.session.s-a", "sidebar.session.s-b"];
    let fill = |world: &World, key: &str| {
        world
            .runtime()
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .map(|e| e.fill)
            .unwrap_or_else(|| panic!("{key} is drawn"))
    };
    let plain = rows.map(|row| fill(&world, row));
    let outlined = |world: &World| rows.map(|row| edged_in_accent(world, row));
    let lit = |world: &World| [0, 1].map(|i| fill(world, rows[i]) != plain[i]);
    assert_eq!(outlined(&world), [false, false]);

    let surface = "sidebar.session.s-b.chain.popover";
    let here = |world: &World, row: usize| {
        texts(world, &format!("{surface}.agent.{row}"))
            .iter()
            .any(|said| said == "here")
    };
    rest_on(&mut world, rows[1]);
    assert_eq!(outlined(&world), [false, true]);
    assert_eq!(lit(&world), [false, true]);
    assert!(
        !edged_in_accent(&world, surface),
        "a hovered chain does not hold the keyboard"
    );

    details_shortcut(&mut world);
    assert!(
        edged_in_accent(&world, surface),
        "the pinned chain's edge says it holds the keyboard"
    );
    assert!(!here(&world, 1), "the picked row needs no second mark");
    key(&mut world, Key::Up);
    assert_eq!(
        outlined(&world),
        [false, true],
        "the sidebar keeps the outline on the agent the chain opened from"
    );
    assert!(lit(&world)[0], "and lights the one the chain picks");
    assert!(here(&world, 1), "the chain says which agent it opened from");

    key(&mut world, Key::Escape);
    assert_eq!(outlined(&world), [false, false]);
    assert!(!lit(&world)[0]);
    rest(&mut world);
}

#[test]
fn a_press_on_a_headers_chain_opens_it_without_selecting_its_pane() {
    let mut world = start_with(vec![
        with_role(
            "Orchestrator",
            "orchestrator",
            session("a", "Coordinate identity", None),
        ),
        with_role(
            "Builder",
            "builder",
            delegate_of("b", "Build navigator", "a"),
        ),
    ]);
    let selected = world.daemon.sent_of("desktop_show_leaf").len();
    world.gesture(|app| app.click(Target::key("tile.b.role")));
    assert!(chain(&world).is_some());
    assert_eq!(
        world.daemon.sent_of("desktop_show_leaf").len(),
        selected,
        "the press opened the chain and left the pane unselected"
    );
    rest(&mut world);
}

#[test]
fn escape_closes_a_shown_chain_and_still_reaches_the_terminal_and_a_hidden_row_takes_its_chain_away()
 {
    let mut world = start_with(vec![
        session("a", "root session", None),
        delegate_of("b", "child", "a"),
    ]);
    let pane = middle(&world, "tile.a");
    world.gesture(|app| app.click_at(pane));
    rest_on(&mut world, "sidebar.session.s-b");
    assert!(chain(&world).is_some());
    key(&mut world, Key::Escape);
    assert_eq!(chain(&world), None);
    let escapes: Vec<_> = world
        .daemon
        .sent_of("pty_input")
        .into_iter()
        .filter(|r| r["id"] == "r-a" && r["data"] == "\u{1b}")
        .collect();
    assert_eq!(escapes.len(), 1, "the agent got its Escape");

    world.advance(Duration::from_millis(500));
    rest_on(&mut world, "sidebar.session.s-a");
    assert!(chain(&world).is_some());
    world.gesture(|app| {
        app.update(|state, tx| {
            attn_app::dispatch(state, Action::SessionToggleSidebar, tx);
        })
    });
    assert_eq!(chain(&world), None, "the chain goes with its row");
    rest(&mut world);
}

#[test]
fn a_headers_chain_shown_by_hover_stays_while_the_pointer_rests_on_it_after_coming_from_a_rows_chain()
 {
    let mut world = start_with(vec![
        with_role(
            "Orchestrator",
            "orchestrator",
            session("a", "Coordinate identity", None),
        ),
        with_role(
            "Builder",
            "builder",
            delegate_of("b", "Build navigator", "a"),
        ),
    ]);
    rest_on(&mut world, "sidebar.session.s-b.chain");
    assert!(
        chain(&world).is_some(),
        "resting on the row's chip shows its chain"
    );
    key(&mut world, Key::Escape);
    rest_on(&mut world, "tile.b.role");
    world.advance(Duration::from_secs(1));
    assert_eq!(
        chain(&world).map(|rows| rows.len()),
        Some(2),
        "the row the pointer left does not take away the header's chain"
    );
    details_shortcut(&mut world);
    assert_eq!(
        focused(&world).as_deref(),
        Some("tile.b.role.popover"),
        "and the shortcut gives the header's chain the keyboard"
    );
    rest(&mut world);
}

#[test]
fn escape_closes_a_shown_chain_at_once_while_a_control_holds_the_keyboard() {
    let mut world = start_from(InitialStateMessage {
        desktops: Some(vec![Desktop {
            panes: Vec::new(),
            ..desktop("a")
        }]),
        sessions: Some(vec![
            with_role(
                "Orchestrator",
                "orchestrator",
                session("a", "Coordinate identity", None),
            ),
            with_role(
                "Builder",
                "builder",
                delegate_of("b", "Build navigator", "a"),
            ),
        ]),
        crew: Some(vec![attn_protocol::CrewMember {
            id: "chief-key".into(),
            name: "Captain".into(),
            chief: Some(true),
            profile_id: "work".into(),
            revision: 1,
            resolved_agent: "claude".into(),
            ..Default::default()
        }]),
        ..InitialStateMessage::new()
    });
    key(&mut world, Key::Escape);
    world.gesture(|app| app.click(Target::key("chief-slot")));
    key(&mut world, Key::Escape);
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("chief-slot"),
        "dismissing the Chief's setup the user opened leaves the keyboard on its slot"
    );
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: profile(),
        desktops: vec![desktop("a")],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    rest_on(&mut world, "tile.b.role");
    assert!(chain(&world).is_some());
    key(&mut world, Key::Escape);
    assert_eq!(
        chain(&world),
        None,
        "Escape takes the chain off screen at once"
    );
    rest(&mut world);
}

#[test]
fn session_ids_of_the_same_length_stand_equally_wide_in_their_headers() {
    let ids = ["iiiiiiii", "wwwwwwww"];
    let mut on = desktop("a");
    for (pane, id) in on.panes.iter_mut().zip(ids) {
        pane.session_id = id.into();
    }
    let mut world = start_on(
        ids.iter()
            .map(|id| session(id, "ledger sweep", None))
            .collect(),
        vec![on],
    );
    let [_, _, narrow, _] = world.rect("tile.a.id");
    let [_, _, wide, _] = world.rect("tile.b.id");
    assert!(
        (narrow - wide).abs() < 0.5,
        "{} stands {narrow} wide and {} {wide}",
        ids[0],
        ids[1]
    );
}

fn judged(mut session: Session, verdict: &str, label: Option<&str>, reason: &str) -> Session {
    session.attention = Some(SessionAttention {
        verdict: verdict.into(),
        decider: "rule:unread_report".into(),
        reason: reason.into(),
        label: label.map(str::to_owned),
        at: "2026-11-27T21:00:00Z".into(),
        ..Default::default()
    });
    session
}

fn verdict_chip(world: &World, leaf: &str) -> Option<(String, Option<String>)> {
    world
        .screen()
        .find(Target::key(format!("tile.{leaf}.verdict")))
        .map(|n| (n.name.unwrap_or_default(), n.description))
}

fn tooltip_of(world: &mut World, key: &str) -> Option<String> {
    rest_on(world, key);
    world.advance(Duration::from_secs(1));
    world
        .runtime()
        .help_tooltip()
        .map(|(text, _)| text.to_owned())
}

#[test]
fn a_turn_the_supervisor_opened_says_its_reason_on_the_tile_and_whole_in_the_tooltip() {
    let reason = "Its 02:10 report hasn't reached you";
    let mut world = start(
        judged(
            session("a", "docs", None),
            "open",
            Some("unread report"),
            reason,
        ),
        session("b", "api", None),
    );
    assert_eq!(
        verdict_chip(&world, "a"),
        Some((
            "unread report".to_owned(),
            Some(format!("{reason}\nOpened by the supervisor"))
        ))
    );
    assert_eq!(verdict_chip(&world, "b"), None);
    assert_eq!(
        tooltip_of(&mut world, "tile.a.verdict").as_deref(),
        Some(format!("{reason}\nOpened by the supervisor").as_str())
    );
}

#[test]
fn a_finished_agent_says_so_on_the_tile_and_that_settling_closes_it() {
    let mut world = start(
        judged(
            session("a", "docs", None),
            "finished",
            None,
            "Nothing is left for anyone",
        ),
        session("b", "api", None),
    );
    assert_eq!(
        verdict_chip(&world, "a"),
        Some((
            "finished".to_owned(),
            Some("Nothing is left for anyone\nSettle closes it".to_owned())
        ))
    );
    assert_eq!(
        tooltip_of(&mut world, "tile.a.verdict").as_deref(),
        Some("Nothing is left for anyone\nSettle closes it")
    );
}

#[test]
fn the_chip_follows_the_daemons_verdict_says_needs_you_without_its_words_and_goes_when_dropped() {
    let mut world = start(session("a", "docs", None), session("b", "api", None));
    assert_eq!(verdict_chip(&world, "a"), None);
    changes(
        &mut world,
        judged(
            session("a", "docs", None),
            "open",
            None,
            "CI stopped an hour ago",
        ),
    );
    assert_eq!(
        verdict_chip(&world, "a").map(|(said, _)| said).as_deref(),
        Some("needs you")
    );
    changes(
        &mut world,
        judged(session("a", "docs", None), "quiet", None, "CI is running"),
    );
    assert_eq!(
        verdict_chip(&world, "a"),
        None,
        "a quiet verdict draws nothing"
    );
    changes(
        &mut world,
        judged(
            session("a", "docs", None),
            "finished",
            None,
            "Nothing is left",
        ),
    );
    assert_eq!(
        verdict_chip(&world, "a").map(|(said, _)| said).as_deref(),
        Some("finished")
    );
    changes(&mut world, session("a", "docs", None));
    assert_eq!(verdict_chip(&world, "a"), None);
}

#[test]
fn the_supervisors_verdict_adds_nothing_to_the_sidebar() {
    let reason = "Its 02:10 report hasn't reached you";
    let plain = start(session("a", "docs", None), session("b", "api", None));
    let judged = start(
        judged(
            session("a", "docs", None),
            "open",
            Some("unread report"),
            reason,
        ),
        session("b", "api", None),
    );
    let sidebar = |world: &World| world.screen().descendants(Target::key("sidebar"));
    assert!(!sidebar(&plain).is_empty(), "the sidebar shows");
    assert_eq!(sidebar(&judged), sidebar(&plain));
    let tree = judged.screen().to_string();
    assert_eq!(
        tree.matches(reason).count(),
        1,
        "only the tile's chip carries the reason: {tree}"
    );
}

#[test]
fn a_narrow_tile_keeps_the_supervisors_chip_as_its_mark_with_the_reason_in_its_tooltip() {
    let reason = "Its 02:10 report hasn't reached you";
    let mut world = start_sized_from(
        InitialStateMessage {
            desktops: Some(vec![desktop("a")]),
            sessions: Some(vec![
                judged(
                    session("a", LONG, None),
                    "open",
                    Some("unread report"),
                    reason,
                ),
                session("b", "api", None),
            ]),
            ..InitialStateMessage::new()
        },
        (440.0, 600.0),
    );
    let [_, _, w, _] = world
        .runtime()
        .presented("tile.a.verdict")
        .expect("the chip is drawn")
        .0;
    assert!(w < 40.0, "the chip is its mark alone, {w} wide");
    assert_eq!(
        tooltip_of(&mut world, "tile.a.verdict").as_deref(),
        Some(format!("{reason}\nOpened by the supervisor").as_str())
    );
}

const LONG: &str = "attn--ds-page-blocks-delegation-appearance-landing-two · migrate-production-permissions-worktree";
