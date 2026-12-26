use std::time::Duration;

use attn_app::{Action, Binding, Keymap};
use attn_protocol::{
    ActorView, ClosedDispatcher, CommandUsage, Desktop, DesktopPane, GetCommandUsageResultMessage,
    InitialStateMessage, OutpostInfo, OutpostsUpdatedMessage, Profile,
    RecordCommandUsageResultMessage, Seed, SeedWaitView, Session, SessionDelegationRole,
    SessionLedgerEntry, SessionPullRequest, SessionStateChangedMessage, SessionUsage, WaitTender,
};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Daemon, Target, World, key_event, message};
use rune::{Key, KeyEvent, Mods};

const SIZE: (f32, f32) = (1600.0, 900.0);
const DESKTOP: &str = "work/desktop_1";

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

fn rest(world: &mut World) {
    world.advance(Duration::from_secs(2));
    assert!(world.runtime_rests_for(Duration::from_secs(30)));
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
fn with_vim_keys_on_j_and_k_pick_pinned_pull_request_details_and_the_foot_names_them() {
    let mut world = start_from(InitialStateMessage {
        settings: Some([("vim_mode_enabled".to_owned(), "true".to_owned())].into()),
        desktops: Some(vec![desktop("a")]),
        sessions: Some(vec![
            with_pull_requests(vec![
                pull_request(71, "open", "2026-08-30T12:00:00Z"),
                pull_request(60, "merged", "2026-08-01T12:00:00Z"),
            ]),
            session("b", "docs", None),
        ]),
        ..InitialStateMessage::new()
    });
    world.gesture(|app| app.click(Target::key("tile.a.details")));
    let shown = details(&world).expect("a press pins the details");
    assert!(shown.lines().any(|l| l == "↑ ↓ j k move"), "{shown}");
    key(&mut world, Key::Text("j".into()));
    assert!(details(&world).is_some_and(|d| d.starts_with("Pull request attn#60")));
    key(&mut world, Key::Text("k".into()));
    assert!(details(&world).is_some_and(|d| d.starts_with("Pull request attn#71")));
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
fn a_header_names_its_best_pull_request_by_title_with_the_first_thing_in_its_way_and_none_when_all_are_closed()
 {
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
            74,
            "open",
        ),
        (
            "an open one over a newer merged one",
            vec![
                pull_request(74, "merged", "2026-08-30T14:00:00Z"),
                with(71, "open", Some("pending"), None, None),
            ],
            71,
            "checks running",
        ),
        (
            "a draft over a newer merged one",
            vec![
                pull_request(71, "merged", "2026-08-30T13:00:00Z"),
                pull_request(74, "draft", "2026-08-30T12:00:00Z"),
            ],
            74,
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
            71,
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
            71,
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
            71,
            "changes requested",
        ),
        (
            "ready to merge once approved with a clean merge",
            vec![with(71, "open", None, Some("approved"), Some("clean"))],
            71,
            "ready to merge",
        ),
        (
            "only approved while the merge is blocked",
            vec![with(71, "open", None, Some("approved"), Some("blocked"))],
            71,
            "approved",
        ),
        (
            "only approved while its branch is behind the base",
            vec![with(71, "open", None, Some("approved"), Some("behind"))],
            71,
            "approved",
        ),
        (
            "ready to merge once approved with a merge that runs hooks",
            vec![with(71, "open", None, Some("approved"), Some("has_hooks"))],
            71,
            "ready to merge",
        ),
        (
            "merged whatever its checks did",
            vec![with(71, "merged", Some("failure"), None, None)],
            71,
            "merged",
        ),
        (
            "a merged one when no open one is left",
            vec![
                pull_request(71, "merged", "2026-08-30T10:00:00Z"),
                pull_request(74, "closed", "2026-08-30T12:00:00Z"),
            ],
            71,
            "merged",
        ),
    ] {
        changes(&mut world, with_pull_requests(prs));
        let shown = texts(&world, "tile.a.provenance");
        let details = format!("Pull request attn#{named} details");
        assert!(shown.contains(&details), "{case}: {details:?} in {shown:?}");
        assert!(
            shown.iter().any(|s| s == status),
            "{case}: {status:?} in {shown:?}"
        );
        let line = texts(&world, "tile.a.subline");
        let title = format!("Change {named}");
        assert!(line.contains(&title), "{case}: {title:?} in {line:?}");
    }

    changes(
        &mut world,
        with_pull_requests(vec![
            pull_request(71, "closed", "2026-08-30T10:00:00Z"),
            pull_request(74, "closed", "2026-08-30T12:00:00Z"),
        ]),
    );
    assert!(
        world
            .screen()
            .find(Target::key("tile.a.provenance"))
            .is_none()
    );
    rest(&mut world);
}

/// The agent `a` with something in every place of its header, on the machine `studio`, which
/// answers or not.
fn full_header(reach: &str) -> InitialStateMessage {
    let mut seed = super::garden::seed("s-sweep", "Sweep every ledger row that lost its session");
    seed.claimed = true;
    seed.tender = Some(attn_protocol::PartyView {
        name: "ledger sweep".into(),
        r#ref: "session:s-a".into(),
        session_id: Some("s-a".into()),
    });
    let mut pr = pull_request(71, "open", "2026-08-30T12:00:00Z");
    pr.ci_status = Some("failure".into());
    let usage = SessionUsage {
        cost_usd: Some(4.2),
        total_tokens: 1_248_000,
        models: vec![attn_protocol::SessionUsageModel {
            model: "opus".into(),
            total_tokens: 1_248_000,
            cost_usd: Some(4.2),
            ..attn_protocol::SessionUsageModel::default()
        }],
        ..SessionUsage::default()
    };
    InitialStateMessage {
        desktops: Some(vec![desktop("a")]),
        sessions: Some(vec![
            Session {
                host: Some("studio-id".into()),
                pull_requests: Some(vec![pr]),
                auto_settle_held: Some(true),
                attention: Some(attn_protocol::SessionAttention {
                    verdict: "open".into(),
                    reason: "Its report has not reached you".into(),
                    label: Some("unread report".into()),
                    ..attn_protocol::SessionAttention::default()
                }),
                ..with_role(
                    "Builder",
                    "builder",
                    session("a", "ledger sweep · Builder", Some(usage)),
                )
            },
            session("b", "docs", None),
        ]),
        seeds: Some(vec![seed]),
        asks: Some(vec![super::asks::ask(
            "a-cache",
            "s-a",
            "Which cache store should the sweep read first?",
            5,
            vec![],
        )]),
        outposts: Some(vec![OutpostInfo {
            reach: reach.into(),
            ..studio("studio")
        }]),
        ..InitialStateMessage::new()
    }
}

fn draws(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

#[test]
fn a_header_of_any_width_shows_every_signal_inside_its_tile_and_an_offline_machine_always() {
    for reach in ["reachable", "unreachable"] {
        let mut world = start_sized_from(full_header(reach), (2400.0, 900.0));
        let mut machine_shown = Vec::new();
        for width in [2400.0, 1400.0, 1100.0, 700.0, 500.0, 420.0] {
            world.resize((width, 900.0));
            let [left, _, tile, _] = world.rect("tile.a");
            for signal in ["settling", "verdict", "ask"] {
                let [x, _, w, _] = world.rect(&format!("tile.a.{signal}"));
                assert!(
                    w > 0.0 && x >= left && x + w <= left + tile,
                    "{reach}: {signal} at {x} and {w} wide in a tile at {left} and {tile} wide"
                );
            }
            machine_shown.push(draws(&world, "tile.a.host"));
        }
        assert!(machine_shown[0], "{reach}: a wide tile names its machine");
        assert_eq!(
            machine_shown.contains(&false),
            reach == "reachable",
            "only a machine that answers gives up its place: {machine_shown:?}"
        );
        rest(&mut world);
    }
}

#[test]
fn a_piece_that_a_narrow_header_drops_stays_while_its_popover_is_open() {
    let mut world = start_sized_from(full_header("reachable"), (2400.0, 900.0));
    let narrow = (420.0, 900.0);
    for piece in ["usage", "role"] {
        let (button, popover) = (format!("tile.a.{piece}"), format!("tile.a.{piece}.popover"));
        world.resize(narrow);
        assert!(!draws(&world, &button), "a narrow header drops {piece}");

        world.resize((2400.0, 900.0));
        world.gesture(|app| app.click(Target::key(button.as_str())));
        world.resize(narrow);
        assert!(draws(&world, &popover));
        let [left, _, tile, _] = world.rect("tile.a");
        let [x, _, w, _] = world.rect(&button);
        assert!(w > 0.0 && x >= left && x + w <= left + tile, "{piece}");

        key(&mut world, Key::Escape);
        assert!(!draws(&world, &popover));
        assert!(!draws(&world, &button), "{piece} goes with its popover");
    }
    rest(&mut world);
}

#[test]
fn a_header_of_any_width_opens_the_chain_from_the_role_and_renames_from_the_actions() {
    for signals in [true, false] {
        let mut home = full_header("reachable");
        if !signals {
            for session in home.sessions.iter_mut().flatten() {
                session.auto_settle_held = None;
                session.attention = None;
            }
        }
        let mut world = start_sized_from(home, (2400.0, 900.0));
        let mut pressed = 0;
        for width in [
            2400.0, 1400.0, 1100.0, 900.0, 800.0, 700.0, 600.0, 500.0, 420.0,
        ] {
            world.resize((width, 900.0));
            if draws(&world, "tile.a.role") {
                world.gesture(|app| app.click(Target::key("tile.a.role")));
                assert!(draws(&world, "tile.a.role.popover"), "the role at {width}");
                key(&mut world, Key::Escape);
                pressed += 1;
            }
            world.gesture(|app| app.click(Target::key("tile.a.rename")));
            assert!(draws(&world, "session.rename.field"), "rename at {width}");
            key(&mut world, Key::Escape);
        }
        assert!(pressed > 4, "the role shows at most widths, not {pressed}");
    }
}

#[test]
fn a_header_copies_its_agents_whole_session_id_by_pointer_and_by_keyboard() {
    let ids = [
        "3c167c11-05cf-4e3b-8097-fe8e8292d806",
        "79852a17-ae89-4105-9fd4-d8666d4db016",
    ];
    let mut shown = desktop("a");
    let sessions = ["a", "b"].iter().zip(ids).zip(&mut shown.panes);
    let sessions = sessions.map(|((pane, id), shown)| {
        shown.session_id = id.into();
        Session {
            id: id.into(),
            ..session(pane, "ledger sweep", None)
        }
    });
    let mut world = start_on(sessions.collect(), vec![shown]);
    world.gesture(|app| app.click(Target::key("tile.b.id")));
    let copied = |world: &World| world.clipboard.text().map(|t| t.to_string());
    assert_eq!(copied(&world).as_deref(), Some(ids[1]));

    world.gesture(|app| app.update(|_, tx| tx.focus("tile.a.rename", true)));
    key(&mut world, Key::Tab);
    assert_eq!(focused(&world).as_deref(), Some("tile.a.id"));
    world.gesture(|app| app.press("space"));
    assert_eq!(copied(&world).as_deref(), Some(ids[0]));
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
fn a_pinned_chain_starts_on_its_agent_walks_with_the_arrows_home_and_end_steps_sideways_to_a_dispatcher_or_first_delegate_and_opens_with_return()
 {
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
    for (pressed, lands) in [
        (Key::Right, 1),
        (Key::Right, 2),
        (Key::Right, 2),
        (Key::Left, 1),
        (Key::Left, 0),
        (Key::Left, 0),
        (Key::End, 3),
        (Key::Left, 0),
    ] {
        key(&mut world, pressed.clone());
        assert_eq!(picked(&world), Some(lands), "after {pressed:?}");
    }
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

fn session_actor(id: &str) -> ActorView {
    ActorView {
        name: format!("s-{id}"),
        r#ref: format!("session:s-{id}"),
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
fn the_details_list_pull_requests_open_then_merged_then_closed_newest_first_say_each_ones_checks_review_merge_and_what_stands_in_the_way_and_open_it_from_its_title()
 {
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
        pull_request(60, "merged", "2026-08-31T12:00:00Z"),
        "success",
        "approved",
        "clean",
    );
    let mut world = start(
        with_pull_requests(vec![
            pull_request(69, "closed", "2026-09-01T12:00:00Z"),
            merged,
            behind,
            watched,
            failing,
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
    assert_eq!(listed, ["#71", "#72", "#70", "#60", "#69"]);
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
        ["victorarias/attn#60", "73d ago", "Change 60", "Merged"],
        "a merged pull request has no checks, review or merge left to show"
    );
    assert_eq!(
        world
            .screen()
            .find(Target::role("button").name("Change 60"))
            .and_then(|n| n.description)
            .as_deref(),
        Some("Open attn#60 on GitHub")
    );
    world.gesture(|app| app.click(Target::role("button").name("Change 60")));
    assert_eq!(
        world.opened_links(),
        ["https://github.com/victorarias/attn/pull/60"]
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
            "attn--sweep (2) · Codex",
            "attn--sweep-links · Codex",
            "attn--sweep-terms · Codex",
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
        (1, "attn--sweep (2)", None),
        (2, "-links", Some("wants approval")),
        (3, "-terms", Some("waiting for you")),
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
    key(&mut world, Key::End);
    key(&mut world, Key::Up);
    assert_eq!(
        named(&world, format!("{surface}.picked.name")).as_deref(),
        Some("attn--sweep-terms"),
        "the picked agent's details name it whole where its row folds it"
    );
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
    world
        .screen()
        .find(Target::key(format!("tile.{leaf}.host.name")))?
        .name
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
        under_closed("uploads", "sync uploads", &sync),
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
            ("sync uploads".to_owned(), 3),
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

fn typed(world: &mut World, text: &str) {
    key(world, Key::Text(text.into()));
}

#[test]
fn with_vim_keys_on_h_j_k_l_walk_a_pinned_chain_as_the_arrows_and_l_leaves_the_ledger_alone() {
    let sync = closed_orchestrator("sync", "sync plan", "b");
    for vim in [true, false] {
        let mut world = start_from(InitialStateMessage {
            settings: Some([("vim_mode_enabled".to_owned(), vim.to_string())].into()),
            desktops: Some(vec![desktop("a")]),
            sessions: Some(vec![
                delegate_of("a", "push review", "push"),
                session("b", "notebook", None),
                under_closed("push", "sync push", &sync),
                under_closed("uploads", "sync uploads", &sync),
            ]),
            ..InitialStateMessage::new()
        });
        let picked = |world: &World| {
            (0..5).find(|i| {
                world
                    .screen()
                    .find(Target::key(format!("tile.a.role.popover.agent.{i}")))
                    .is_some_and(|n| n.is("selected"))
            })
        };
        world.gesture(|app| app.click(Target::key("tile.a.role")));
        assert_eq!(picked(&world), Some(3));
        let moves = if vim {
            "↑ ↓ ← → h j k l move"
        } else {
            "↑ ↓ ← → move"
        };
        let words = texts(&world, "tile.a.role.popover");
        assert!(words.contains(&moves.to_owned()), "vim {vim}: {words:?}");

        if !vim {
            for letter in ["j", "k", "h"] {
                typed(&mut world, letter);
                assert_eq!(picked(&world), Some(3), "vim off: {letter} does not move");
            }
            key(&mut world, Key::Up);
            assert_eq!(picked(&world), Some(2), "the arrows still walk");
            rest(&mut world);
            continue;
        }
        for (letter, lands) in [("k", 2), ("k", 1), ("l", 2), ("h", 1), ("j", 2), ("j", 3)] {
            typed(&mut world, letter);
            assert_eq!(picked(&world), Some(lands), "after {letter}");
        }
        key(&mut world, Key::Up);
        assert_eq!(picked(&world), Some(2), "the arrows still walk");
        typed(&mut world, "k");
        assert_eq!(picked(&world), Some(1), "on the closed orchestrator");
        typed(&mut world, "l");
        assert!(
            chain(&world).is_some(),
            "l moves on the closed orchestrator instead of opening its ledger row"
        );
        assert_eq!(picked(&world), Some(2));
        rest(&mut world);
    }
}

fn chip(world: &World, row: &str) -> Option<String> {
    world
        .screen()
        .find(Target::key(format!("{row}.chain")))?
        .name
}

fn shortcut(action: &Action) -> KeyEvent {
    match Keymap::from_setting(None, attn_testkit::platform()).binding(action) {
        Some(Binding::Chord(chord)) => key_event(&chord),
        other => panic!("{action:?} has no single chord: {other:?}"),
    }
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
