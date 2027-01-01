use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use attn_app::{Action, Keymap};
use attn_protocol::{
    AutomationProvenance, Desktop, DesktopPane, InitialStateMessage, LaunchStep, Profile,
    ProfileActionResultMessage, ProfileArrangementChangedMessage, ProfileID, Session,
    SessionLaunch, SessionRegisteredMessage, SessionStateChangedMessage,
    SessionUnregisteredMessage,
};
use attn_testkit::{Daemon, Target, WALL_START_MS, World};

use super::sidebar::{chord, desktop, pane, session, state};
use super::terminal_ids::slugged;

/// An RFC 3339 instant `minutes` before every world starts.
pub(super) fn ago(minutes: i64) -> String {
    let at = WALL_START_MS / 1000 - minutes * 60;
    let (days, secs) = (at.div_euclid(86_400), at.rem_euclid(86_400));
    let (y, m, d) = civil(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )
}

fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

pub(super) fn turn(id: &str, opened_minutes_ago: i64) -> Session {
    Session {
        turn_owed: Some(true),
        turn_opened_at: Some(ago(opened_minutes_ago)),
        ..session(id, "waiting_input")
    }
}

pub(super) fn home_desktop() -> Desktop {
    Desktop {
        id: "work/home".into(),
        profile_id: ProfileID::new("work"),
        kind: attn_protocol::DesktopKind::Home,
        order_key: "0".into(),
        tree_json: serde_json::json!({
            "type": "tile",
            "tile_id": "tile-module-sessions-home",
            "tile_kind": "module",
            "tile_params": r#"{"module":"sessions","screen":"home"}"#,
        })
        .to_string(),
        active_pane_id: "tile-module-sessions-home".into(),
        revision: 1,
        ..Desktop::default()
    }
}

pub(super) fn from_home(mut message: InitialStateMessage) -> InitialStateMessage {
    (message.desktops.get_or_insert_default()).insert(0, home_desktop());
    message.profiles.as_mut().expect("a profile")[0].current_desktop_id = home_desktop().id;
    message
}

pub(super) fn answer_desktop_switches(daemon: &Daemon, shown: Profile, desktops: Vec<Desktop>) {
    answer_arrangements(daemon, &["desktop_set_current"], shown, desktops);
}

/// As [`answer_desktop_switches`], and the show of an agent or a tile makes it the active one.
pub(super) fn answer_shows(daemon: &Daemon, shown: Profile, desktops: Vec<Desktop>) {
    let commands = [
        "desktop_set_current",
        "desktop_show_session",
        "desktop_show_leaf",
    ];
    answer_arrangements(daemon, &commands, shown, desktops);
}

fn answer_arrangements(
    daemon: &Daemon,
    commands: &[&'static str],
    shown: Profile,
    desktops: Vec<Desktop>,
) {
    let held = Arc::new(Mutex::new((shown, desktops)));
    for &command in commands {
        let held = held.clone();
        daemon.on(command, move |r| {
            let (profile, desktops) = &mut *held.lock().unwrap();
            let asked = |field: &str| r[field].as_str().unwrap_or_default();
            for desktop in desktops.iter_mut() {
                let of_session = (desktop.panes.iter())
                    .find(|pane| pane.session_id.as_str() == asked("session_id"))
                    .map(|pane| pane.pane_id.clone());
                let (shows, leaf) = match command {
                    "desktop_show_session" => (of_session.is_some(), of_session),
                    "desktop_show_leaf" => (
                        desktop.id == asked("desktop_id"),
                        Some(asked("leaf_id").to_owned()),
                    ),
                    _ => (desktop.id == asked("desktop_id"), None),
                };
                if !shows {
                    continue;
                }
                profile.current_desktop_id = desktop.id.clone();
                if let Some(leaf) = leaf {
                    desktop.active_pane_id = leaf;
                    desktop.revision += 1;
                }
            }
            let result = match command {
                "desktop_show_leaf" => "desktop_show_leaf_result",
                _ => "profile_action_result",
            };
            vec![
                attn_testkit::message(ProfileArrangementChangedMessage {
                    profile: profile.clone(),
                    desktops: desktops.clone(),
                    ..ProfileArrangementChangedMessage::new()
                }),
                serde_json::json!({
                    "event": result,
                    "request_id": r["request_id"],
                    "action": command,
                    "success": true,
                }),
            ]
        });
    }
}

pub(super) fn with_home_switching(daemon: Daemon, mut message: InitialStateMessage) -> Daemon {
    let desktops = message.desktops.get_or_insert_with(Vec::new);
    if !desktops
        .iter()
        .any(|d| d.kind == attn_protocol::DesktopKind::Home)
    {
        desktops.insert(0, home_desktop());
    }
    let desktops_saved = desktops.clone();
    let profile_saved = message
        .profiles
        .as_ref()
        .and_then(|p| p.first())
        .cloned()
        .unwrap_or_else(|| Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            ..Profile::default()
        });
    answer_desktop_switches(&daemon, profile_saved, desktops_saved);
    daemon.state(message)
}

pub(super) fn queue(mut message: InitialStateMessage) -> InitialStateMessage {
    message.settings = Some(BTreeMap::from([(
        "queue_mode_enabled".to_owned(),
        "true".to_owned(),
    )]));
    message
}

pub(super) fn crew(id: &str, member: &str, chief: bool) -> Session {
    Session {
        crew_member: Some(member.into()),
        chief_of_staff: chief.then_some(true),
        ..session(id, "working")
    }
}

pub(super) fn snoozed(id: &str, minutes_ahead: i64) -> Session {
    Session {
        turn_owed: Some(true),
        turn_opened_at: Some(ago(30)),
        turn_snoozed_until: Some(ago(-minutes_ahead)),
        ..session(id, "idle")
    }
}

pub(super) fn slotted(mut desktop: Desktop, slot: i64) -> Desktop {
    desktop.shortcut_slot = Some(slot);
    desktop
}

/// Every agent on one desktop, in the order given.
pub(super) fn one_desktop(sessions: Vec<Session>) -> InitialStateMessage {
    let panes = sessions
        .iter()
        .enumerate()
        .map(|(i, s)| pane("d1", &format!("p{i}"), s.id.as_str()))
        .collect();
    state(sessions, vec![slotted(desktop("d1", "a", "", panes), 1)])
}

fn the_queue() -> InitialStateMessage {
    queue(one_desktop(vec![
        crew("chief", "chief", true),
        turn("t-new", 5),
        session("w1", "working"),
        turn("t-old", 120),
        snoozed("s1", 360),
    ]))
}

/// The queue list's rows and headings top to bottom, by key (flattening the waiting well, and
/// leaving out the role chips above it).
fn lines(world: &World) -> Vec<String> {
    let mut out = Vec::new();
    for node in world.screen().children(Target::key("sidebar.queue")) {
        match node.key.as_deref() {
            Some("queue.waiting-well") => {
                out.extend(
                    world
                        .screen()
                        .children(Target::key("queue.waiting-well"))
                        .into_iter()
                        .filter_map(|n| n.key),
                );
            }
            Some("queue.chips") | None => {}
            Some(key) => out.push(key.to_owned()),
        }
    }
    out
}

fn keys_of(action: Action) -> String {
    let keymap = Keymap::from_setting(None, attn_testkit::platform());
    keymap.label(keymap.binding(&action).unwrap())
}

fn name(world: &World, key: &str) -> String {
    world
        .screen()
        .get(Target::key(key))
        .name
        .unwrap_or_default()
}

fn shown(world: &World) -> Vec<String> {
    world
        .daemon
        .sent_of("desktop_show_session")
        .iter()
        .map(|m| m["session_id"].as_str().unwrap_or_default().to_owned())
        .collect()
}

#[test]
fn the_queue_sidebar_anchors_the_chief_above_the_owed_turns_oldest_first_and_keeps_the_rest_behind_the_list()
 {
    let world = World::start(Daemon::scripted().state(the_queue()));

    assert!(
        world
            .screen()
            .find(Target::key("sidebar.crew.session.chief"))
            .is_some()
    );
    assert!(
        world
            .screen()
            .find(Target::key("queue.waiting-well"))
            .is_some()
    );
    assert_eq!(
        lines(&world),
        [
            "queue.waiting-head",
            "queue-turn.t-old",
            "queue-turn.t-new",
            "queue.agents-toggle",
        ]
    );
    assert_eq!(name(&world, "queue.waiting-head"), "2 waiting");
    assert_eq!(name(&world, "queue-turn.t-old.age"), "2h");
    assert_eq!(name(&world, "queue-turn.t-new.age"), "5m");
    assert_eq!(name(&world, "queue-turn.t-old.slot"), "1");
    assert_eq!(name(&world, "queue.agents-toggle"), "3 more agents");
    assert_eq!(name(&world, "queue.agents-counts"), "2 working · 1 snoozed");
}

#[test]
fn in_desktop_flow_the_jump_key_opens_the_oldest_agent_waiting_for_the_user_runs_and_crew_included()
{
    let idle_owed = Session {
        turn_owed: Some(true),
        turn_opened_at: Some(ago(300)),
        ..session("idle-owed", "idle")
    };
    let waiting = |id: &str, minutes: i64| Session {
        turn_opened_at: Some(ago(minutes)),
        ..session(id, "waiting_input")
    };
    let run = Session {
        automation: Some(AutomationProvenance {
            definition_name: "nightly".into(),
            run_id: "r1".into(),
            ..AutomationProvenance::default()
        }),
        ..waiting("run", 60)
    };
    let member = Session {
        crew_member: Some("ops".into()),
        ..waiting("member", 90)
    };
    let mut world = World::start(Daemon::scripted().state(one_desktop(vec![
        idle_owed,
        waiting("plain", 10),
        run,
        member,
    ])));

    world.gesture(|app| app.key(chord(Action::SessionJumpToWaiting)));
    assert_eq!(shown(&world), ["member"]);

    changes(
        &mut world,
        Session {
            state: attn_protocol::SessionState::Working,
            ..waiting("member", 90)
        },
    );
    world.gesture(|app| app.key(chord(Action::SessionJumpToWaiting)));
    assert_eq!(shown(&world), ["member", "run"]);
}

#[test]
fn in_queue_flow_moving_focus_up_or_down_past_the_last_tile_steps_the_queue_not_the_desktop() {
    let alone = |d: &str, order: &str, slot: i64, s: &str| {
        slotted(
            desktop(d, order, "", vec![pane(d, &format!("p-{s}"), s)]),
            slot,
        )
    };
    let mut world = World::start(Daemon::scripted().state(queue(state(
        vec![turn("t-new", 5), turn("t-old", 120), turn("t-mid", 60)],
        vec![
            alone("d2", "b", 2, "t-old"),
            alone("d1", "a", 1, "t-new"),
            alone("d3", "c", 3, "t-mid"),
        ],
    ))));
    world.gesture(|app| app.click(Target::key("queue-turn.t-old")));
    world.gesture(|app| app.key(chord(Action::TerminalFocusDown)));
    world.gesture(|app| app.key(chord(Action::TerminalFocusUp)));

    assert_eq!(shown(&world), ["t-old", "t-mid", "t-new"]);
}

#[test]
fn the_opened_list_shows_working_and_snoozed_agents_and_its_filter_narrows_them_never_the_turns() {
    let mut world = World::start(Daemon::scripted().state(the_queue()));

    world.gesture(|app| app.click(Target::key("queue.agents-toggle")));
    assert_eq!(
        lines(&world)[3..],
        [
            "queue.agents-toggle",
            "queue.filter",
            "queue.role.crew",
            "queue-settled.chief",
            "queue.role.sessions",
            "queue-settled.w1",
            "queue-snoozed.s1",
        ]
    );
    assert_eq!(name(&world, "queue.role.crew"), "Crew 1");
    assert_eq!(name(&world, "queue.role.sessions"), "Sessions 2");
    assert!(!name(&world, "queue-snoozed.s1.age").is_empty());

    world.gesture(|app| app.type_text("s1"));
    assert_eq!(
        lines(&world),
        [
            "queue.waiting-head",
            "queue-turn.t-old",
            "queue-turn.t-new",
            "queue.agents-toggle",
            "queue.filter",
            "queue.role.sessions",
            "queue-snoozed.s1",
        ]
    );

    world.gesture(|app| app.click(Target::key("queue.agents-toggle")));
    world.gesture(|app| app.click(Target::key("queue.agents-toggle")));
    assert!(
        lines(&world).contains(&"queue-settled.w1".to_owned()),
        "closing forgets the filter"
    );
}

#[test]
fn the_opened_list_s_filter_finds_an_agent_by_its_name_its_seed_s_id_or_its_seed_s_slug() {
    let mut initial = queue(one_desktop(vec![
        tending("w1", "s-mzfdzj"),
        tending("w2", "s-7k3f9m"),
        session("w3", "working"),
    ]));
    initial.seeds = Some(vec![
        slugged("s-mzfdzj", "retry-uploads", &ago(60)),
        slugged("s-7k3f9m", "mermaid-grid", &ago(60)),
    ]);
    let mut world = World::start(Daemon::scripted().state(initial));

    for (typed, found) in [
        ("W3", "queue-settled.w3"),
        ("s-MZF", "queue-settled.w1"),
        ("Uploads", "queue-settled.w1"),
        ("mermaid", "queue-settled.w2"),
    ] {
        world.gesture(|app| app.click(Target::key("queue.agents-toggle")));
        world.gesture(|app| app.type_text(typed));
        let shown: Vec<String> = (lines(&world).into_iter())
            .filter(|line| line.starts_with("queue-settled."))
            .collect();
        assert_eq!(shown, [found], "typing {typed}");
        world.gesture(|app| app.click(Target::key("queue.agents-toggle")));
    }
}

pub(super) fn tending(id: &str, seed: &str) -> Session {
    Session {
        seed_id: Some(seed.into()),
        ..session(id, "working")
    }
}

fn with_role(id: &str, builtin: Option<&str>, name: &str) -> Session {
    Session {
        delegation_role: Some(attn_protocol::SessionDelegationRole {
            builtin: builtin.map(attn_protocol::BuiltinDelegationRole::from_wire),
            name: name.into(),
            icon: None,
        }),
        ..session(id, "working")
    }
}

#[test]
fn the_opened_list_groups_agents_into_role_sections_with_counts_and_hides_the_empty_ones() {
    let mut world = World::start(Daemon::scripted().state(queue(one_desktop(vec![
        session("plain", "working"),
        with_role("b1", Some("builder"), "Builder"),
        with_role("o1", Some("orchestrator"), "Orchestrator"),
        with_role("b2", Some("builder"), "Builder"),
        with_role("r1", Some("reviewer"), "Reviewer"),
        with_role("g1", None, "Gardener"),
        crew("chief", "chief", true),
        snoozed("sb", 60),
    ]))));

    world.gesture(|app| app.click(Target::key("queue.agents-toggle")));

    assert_eq!(
        lines(&world)[1..],
        [
            "queue.agents-toggle",
            "queue.filter",
            "queue.role.crew",
            "queue-settled.chief",
            "queue.role.orchestrators",
            "queue-settled.o1",
            "queue.role.builders",
            "queue-settled.b1",
            "queue-settled.b2",
            "queue.role.other-roles",
            "queue-settled.r1",
            "queue-settled.g1",
            "queue.role.sessions",
            "queue-settled.plain",
            "queue-snoozed.sb",
        ]
    );
    assert_eq!(name(&world, "queue.role.builders"), "Builders 2");
    assert_eq!(name(&world, "queue.role.other-roles"), "Other roles 2");
    assert!(
        world
            .screen()
            .find(Target::key("queue.role.pathfinders"))
            .is_none()
    );
}

#[test]
fn pressing_a_role_heading_folds_its_agents_out_of_the_list_and_the_arrow_walk() {
    let mut world = World::start(Daemon::scripted().state(queue(one_desktop(vec![
        with_role("b1", Some("builder"), "Builder"),
        session("plain", "working"),
    ]))));
    world.gesture(|app| app.click(Target::key("queue.agents-toggle")));

    world.gesture(|app| app.click(Target::key("queue.role.builders")));

    assert_eq!(name(&world, "queue.role.builders"), "Builders 1");
    let shown = lines(&world);
    assert!(!shown.contains(&"queue-settled.b1".to_owned()), "{shown:?}");
    assert!(
        shown.contains(&"queue-settled.plain".to_owned()),
        "{shown:?}"
    );
    world.gesture(|app| app.key(plain(rune::Key::Down)));
    assert_eq!(reached(&world).as_deref(), Some("queue-settled.plain"));
    world.gesture(|app| app.key(plain(rune::Key::Down)));
    assert_eq!(reached(&world).as_deref(), Some("queue-settled.plain"));

    world.gesture(|app| app.click(Target::key("queue.agents-toggle")));
    world.gesture(|app| app.click(Target::key("queue.agents-toggle")));
    assert!(
        !lines(&world).contains(&"queue-settled.b1".to_owned()),
        "a folded section stays folded after the list closes and opens"
    );

    world.gesture(|app| app.click(Target::key("queue.role.builders")));
    assert!(lines(&world).contains(&"queue-settled.b1".to_owned()));
}

fn with_role_turn(id: &str, builtin: &str, opened_minutes_ago: i64) -> Session {
    Session {
        turn_owed: Some(true),
        turn_opened_at: Some(ago(opened_minutes_ago)),
        ..with_role(id, Some(builtin), builtin)
    }
}

#[test]
fn a_role_chip_narrows_the_waiting_card_and_the_sections_and_pressing_it_again_or_all_restores_them()
 {
    let mut world = World::start(Daemon::scripted().state(four_roles()));
    world.gesture(|app| app.click(Target::key("queue.agents-toggle")));

    assert_eq!(name(&world, "queue.chip.all"), "All 5");
    assert_eq!(name(&world, "queue.chip.builders"), "Builders 2");
    assert_eq!(name(&world, "queue.chip.pathfinders"), "Pathfinders 1");
    assert!(
        world
            .screen()
            .find(Target::key("queue.chip.prototypers"))
            .is_none()
    );
    assert_eq!(name(&world, "queue.waiting-head"), "2 waiting");

    world.gesture(|app| app.click(Target::key("queue.chip.builders")));

    assert_eq!(name(&world, "queue.waiting-head"), "1 waiting");
    assert_eq!(name(&world, "queue.agents-toggle"), "1 more agent");
    let rows = lines(&world);
    assert!(rows.contains(&"queue-turn.bt".to_owned()), "{rows:?}");
    assert!(rows.contains(&"queue-settled.b1".to_owned()), "{rows:?}");
    for gone in ["queue-turn.pt", "queue-settled.o1", "queue-settled.plain"] {
        assert!(!rows.contains(&gone.to_owned()), "{gone} in {rows:?}");
    }
    assert_eq!(name(&world, "queue.chip.all"), "All 5");

    world.gesture(|app| app.click(Target::key("queue.waiting-head")));
    assert_eq!(shown(&world), ["bt"]);

    world.gesture(|app| app.click(Target::key("queue.chip.builders")));
    assert_eq!(name(&world, "queue.waiting-head"), "2 waiting");
    assert!(lines(&world).contains(&"queue-settled.plain".to_owned()));
}

fn chip_value(world: &World, chip: &str) -> String {
    world
        .screen()
        .get(Target::key(format!("queue.chip.{chip}")))
        .value
        .clone()
        .unwrap_or_default()
}

fn four_roles() -> InitialStateMessage {
    let mut message = queue(one_desktop(vec![
        with_role_turn("bt", "builder", 10),
        with_role_turn("pt", "pathfinder", 20),
        with_role("b1", Some("builder"), "Builder"),
        with_role("o1", Some("orchestrator"), "Orchestrator"),
        session("plain", "working"),
    ]));
    for desktop in message.desktops.as_mut().unwrap() {
        for pane in &mut desktop.panes {
            pane.runtime_id = attn_protocol::TerminalID::new(format!("rt-{}", pane.session_id));
        }
    }
    message
}

#[test]
fn several_role_chips_can_be_on_at_once_and_turning_off_the_last_one_returns_to_all() {
    let mut world = World::start(Daemon::scripted().state(four_roles()));
    world.gesture(|app| app.click(Target::key("queue.agents-toggle")));

    world.gesture(|app| app.click(Target::key("queue.chip.builders")));
    world.gesture(|app| app.click(Target::key("queue.chip.pathfinders")));

    assert_eq!(name(&world, "queue.waiting-head"), "2 waiting");
    assert_eq!(name(&world, "queue.agents-toggle"), "1 more agent");
    let rows = lines(&world);
    for kept in ["queue-turn.bt", "queue-turn.pt", "queue-settled.b1"] {
        assert!(
            rows.contains(&kept.to_owned()),
            "{kept} missing from {rows:?}"
        );
    }
    for gone in ["queue-settled.o1", "queue-settled.plain"] {
        assert!(!rows.contains(&gone.to_owned()), "{gone} in {rows:?}");
    }
    assert_eq!(chip_value(&world, "builders"), "selected");
    assert_eq!(chip_value(&world, "pathfinders"), "selected");
    assert_eq!(chip_value(&world, "all"), "");

    world.gesture(|app| app.click(Target::key("queue.chip.builders")));
    assert_eq!(name(&world, "queue.waiting-head"), "1 waiting");
    assert_eq!(chip_value(&world, "builders"), "");
    assert_eq!(chip_value(&world, "pathfinders"), "selected");

    world.gesture(|app| app.click(Target::key("queue.chip.pathfinders")));
    assert_eq!(name(&world, "queue.waiting-head"), "2 waiting");
    assert_eq!(chip_value(&world, "all"), "selected");
    assert!(lines(&world).contains(&"queue-settled.plain".to_owned()));

    world.gesture(|app| app.click(Target::key("queue.chip.builders")));
    world.gesture(|app| app.click(Target::key("queue.chip.pathfinders")));
    world.gesture(|app| app.click(Target::key("queue.chip.all")));
    assert_eq!(name(&world, "queue.waiting-head"), "2 waiting");
    assert_eq!(chip_value(&world, "all"), "selected");
    assert_eq!(chip_value(&world, "builders"), "");
    assert_eq!(chip_value(&world, "pathfinders"), "");
}

fn launched_on(prefs: &std::path::Path, saved_role: Option<&str>) -> World {
    let mut opened = rune::prefs::Prefs::at(prefs);
    opened
        .set(
            attn_app::whats_new::SEEN_PREF,
            &attn_app::whats_new::RELEASE.to_owned(),
        )
        .unwrap();
    if let Some(role) = saved_role {
        opened.set("sidebar.role_filter", &role.to_owned()).unwrap();
    }
    World::start_with_prefs(Daemon::scripted().state(four_roles()), opened)
}

#[test]
fn the_chosen_roles_survive_a_relaunch_and_a_single_role_saved_by_an_older_app_still_reads() {
    let dir = tempfile::tempdir().unwrap();
    let prefs = dir.path().join("prefs.json");
    let mut world = launched_on(&prefs, None);
    world.gesture(|app| app.click(Target::key("queue.chip.builders")));
    world.gesture(|app| app.click(Target::key("queue.chip.orchestrators")));
    drop(world);

    let world = launched_on(&prefs, None);
    assert_eq!(chip_value(&world, "builders"), "selected");
    assert_eq!(chip_value(&world, "orchestrators"), "selected");
    assert_eq!(chip_value(&world, "pathfinders"), "");
    assert_eq!(name(&world, "queue.waiting-head"), "1 waiting");
    drop(world);

    let world = launched_on(&prefs, Some("pathfinders"));
    assert_eq!(chip_value(&world, "pathfinders"), "selected");
    assert_eq!(chip_value(&world, "builders"), "");
    assert_eq!(name(&world, "queue.waiting-head"), "1 waiting");
}

#[test]
fn the_typed_filter_and_a_role_chip_combine_and_one_role_alone_shows_no_chips() {
    let mut world = World::start(Daemon::scripted().state(queue(one_desktop(vec![
        with_role("b1", Some("builder"), "Builder"),
        with_role("b2", Some("builder"), "Builder"),
        session("plain", "working"),
    ]))));
    world.gesture(|app| app.click(Target::key("queue.agents-toggle")));
    world.gesture(|app| app.click(Target::key("queue.chip.builders")));

    world.gesture(|app| app.type_text("b2"));

    let shown = lines(&world);
    assert!(shown.contains(&"queue-settled.b2".to_owned()), "{shown:?}");
    assert!(!shown.contains(&"queue-settled.b1".to_owned()), "{shown:?}");
    assert!(
        !shown.contains(&"queue-settled.plain".to_owned()),
        "{shown:?}"
    );

    let alone = World::start(Daemon::scripted().state(queue(one_desktop(vec![with_role(
        "b1",
        Some("builder"),
        "Builder",
    )]))));
    assert!(alone.screen().find(Target::key("queue.chips")).is_none());
}

#[test]
fn desktop_flow_shows_no_ages_and_never_wakes_for_them() {
    let world = World::start(Daemon::scripted().state(one_desktop(vec![turn("t-new", 5)])));

    assert!(world.screen().find(Target::key("sidebar.queue")).is_none());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn collapsing_the_desktop_sidebar_leaves_the_rail_with_home_and_every_desktop_by_its_number() {
    let mut message = one_desktop(vec![turn("t1", 5)]);
    message.desktops.as_mut().unwrap().extend([
        slotted(desktop("d2", "b", "Review", vec![]), 2),
        desktop("d3", "c", "Loose", vec![]),
    ]);
    let mut world = World::start(with_home_switching(Daemon::scripted(), from_home(message)));

    world.gesture(|app| app.click(Target::role("button").name("Collapse sidebar")));
    let screen = world.screen();
    assert!(screen.find(Target::key("sidebar")).is_none());
    let home = screen.get(Target::key("rail.home"));
    assert!(
        !home.is("expanded") && !home.is("collapsed"),
        "Home opens nothing, yet says {:?}",
        home.states
    );
    assert_eq!(
        screen.get(Target::key("rail.home")).value.as_deref(),
        Some("current")
    );
    assert_eq!(
        name(&world, "rail.desktop.2"),
        format!("Review ({})", keys_of(Action::DesktopSelect2))
    );
    assert_eq!(name(&world, "rail.desktop.10"), "Loose");
    assert!(
        world
            .screen()
            .find(Target::key("rail.desktop-extras"))
            .is_none()
    );

    world.gesture(|app| app.click(Target::key("rail.desktop.2")));
    let set = world.daemon.sent_of("desktop_set_current");
    assert_eq!(set.last().unwrap()["desktop_id"], "d2");
    assert_eq!(
        world
            .screen()
            .get(Target::key("rail.home"))
            .value
            .as_deref(),
        Some("")
    );
    world.gesture(|app| app.click(Target::key("rail.home")));
    assert_eq!(
        world
            .screen()
            .get(Target::key("rail.home"))
            .value
            .as_deref(),
        Some("current")
    );

    world.gesture(|app| app.click(Target::role("button").name("Show sidebar")));
    assert!(world.screen().find(Target::key("rail")).is_none());
    assert!(
        world
            .screen()
            .find(Target::key("sidebar.desktops"))
            .is_some()
    );
}

#[test]
fn the_focus_terminal_key_takes_the_keys_from_the_agent_filter_back_to_the_agent_on_screen() {
    let mut message = queue(one_desktop(vec![
        turn("t-old", 120),
        session("w1", "working"),
    ]));
    for desktop in message.desktops.as_mut().unwrap() {
        for pane in &mut desktop.panes {
            pane.runtime_id = attn_protocol::TerminalID::new(format!("rt-{}", pane.session_id));
        }
    }
    let mut world = World::start(Daemon::scripted().state(message));
    world.gesture(|app| app.click(Target::key("queue-turn.t-old")));
    world.gesture(|app| app.click(Target::key("queue.agents-toggle")));
    world.gesture(|app| app.type_text("w"));
    assert!(
        world.daemon.sent_of("pty_input").is_empty(),
        "the filter took the w"
    );

    world.gesture(|app| app.key(chord(Action::TerminalOpen)));
    world.gesture(|app| app.type_text("x"));

    let sent = world.daemon.sent_of("pty_input");
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["id"], "rt-t-old");
}

#[test]
fn a_hidden_agent_owing_a_turn_queues_by_default_and_a_crew_member_or_another_profile_s_does_not() {
    let mut message = queue(one_desktop(vec![crew("mate", "mate", false)]));
    message.sessions.as_mut().unwrap().extend([
        Session {
            hidden: Some(true),
            ..turn("h1", 5)
        },
        Session {
            hidden: Some(true),
            profile_id: ProfileID::new("home"),
            ..turn("elsewhere", 5)
        },
    ]);
    let world = World::start(Daemon::scripted().state(message));

    assert!(
        world
            .screen()
            .find(Target::key("sidebar.crew.session.mate"))
            .is_some()
    );
    assert_eq!(
        lines(&world),
        ["queue.waiting-head", "queue-turn.h1", "queue.agents-toggle",]
    );
}

pub(super) fn sent_ids(world: &World, cmd: &str) -> Vec<String> {
    world
        .daemon
        .sent_of(cmd)
        .iter()
        .map(|m| m["session_id"].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// The daemon shows `session` on desktop d1, as it does once the app asked it to.
pub(super) fn daemon_shows(world: &mut World, sessions: &[&Session], session: &str) {
    world.daemon.emit(showing(sessions, session));
    world.settle();
}

pub(super) fn showing(sessions: &[&Session], session: &str) -> ProfileArrangementChangedMessage {
    let panes: Vec<_> = sessions
        .iter()
        .enumerate()
        .map(|(i, s)| pane("d1", &format!("p{i}"), s.id.as_str()))
        .collect();
    let mut d1 = slotted(desktop("d1", "a", "", panes), 1);
    d1.active_pane_id = format!(
        "p{}",
        sessions
            .iter()
            .position(|s| s.id.as_str() == session)
            .unwrap()
    );
    ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: "d1".into(),
            ..Profile::default()
        },
        desktops: vec![home_desktop(), d1],
        ..ProfileArrangementChangedMessage::new()
    }
}

pub(super) fn tile_close_succeeded(world: &mut World, closed_session: Option<&str>) {
    let closes = world.daemon.sent_of("desktop_close_tile");
    world.daemon.reply_to(
        closes.last().expect("the app sent a tile close"),
        ProfileActionResultMessage {
            action: "desktop_close_tile".into(),
            success: true,
            closed_session_id: closed_session.map(attn_protocol::SessionID::new),
            ..ProfileActionResultMessage::new()
        },
    );
    world.settle();
}

pub(super) fn changes(world: &mut World, session: Session) {
    world.daemon.emit(changed(session));
    world.settle();
}

fn changed(session: Session) -> SessionStateChangedMessage {
    SessionStateChangedMessage {
        session,
        ..SessionStateChangedMessage::new()
    }
}

fn settled(id: &str) -> Session {
    session(id, "working")
}

#[test]
fn a_row_settles_its_turn_and_unsnoozes_its_agent_without_opening_it() {
    let mut world = World::start(Daemon::scripted().state(the_queue()));

    world.gesture(|app| app.click(Target::role("button").name("Settle t-old")));
    world.gesture(|app| app.click(Target::key("queue.agents-toggle")));
    world.gesture(|app| app.click(Target::role("button").name("Unsnooze s1")));

    assert_eq!(sent_ids(&world, "settle_turn"), ["t-old"]);
    assert_eq!(sent_ids(&world, "wake_turn"), ["s1"]);
    assert!(shown(&world).is_empty());
    assert!(
        world
            .screen()
            .find(Target::key("queue-turn.t-new.settle"))
            .is_some()
    );
    assert!(
        world
            .screen()
            .find(Target::key("queue-settled.w1.settle"))
            .is_none()
    );
    assert!(
        world
            .screen()
            .find(Target::key("sidebar.crew.session.chief.settle"))
            .is_none()
    );
}

#[test]
fn when_the_turn_on_screen_closes_the_window_moves_to_the_next_turn_then_home_to_follow_the_next() {
    let (a, b) = (turn("a", 30), turn("b", 20));
    let mut world = World::start(with_home_switching(
        Daemon::scripted(),
        queue(one_desktop(vec![a.clone(), b.clone()])),
    ));
    world.gesture(|app| app.click(Target::key("queue-turn.a")));
    assert_eq!(shown(&world), ["a"]);

    changes(&mut world, settled("a"));
    assert_eq!(shown(&world), ["a", "b"], "the next turn opens");

    daemon_shows(&mut world, &[&a, &b], "b");
    changes(&mut world, settled("b"));
    assert_eq!(
        world
            .screen()
            .get(Target::key("sidebar.home"))
            .value
            .as_deref(),
        Some("current"),
        "home after the last turn"
    );

    changes(&mut world, turn("a", 0));
    assert_eq!(
        shown(&world),
        ["a", "b", "a"],
        "home follows the next turn to open"
    );
}

#[test]
fn a_tile_that_still_slides_away_when_the_last_turn_closes_leaves_nothing_over_home() {
    let (a, b) = (turn("a", 30), turn("b", 20));
    let mut world = World::start(with_home_switching(
        Daemon::scripted(),
        queue(one_desktop(vec![a.clone(), b.clone()])),
    ));
    world.gesture(|app| app.click(Target::key("queue-turn.a")));
    changes(&mut world, settled("a"));
    let left = |world: &World| {
        world
            .runtime()
            .presented("tile.p0")
            .map(|(rect, _)| rect[0])
    };
    let stood = left(&world).expect("the tile of a is on screen");

    world.deliver_one_frame(showing(&[&a, &b], "b"));
    world.play(Duration::from_millis(80));
    world.gesture_in_motion(|app| app.key(chord(Action::SessionSettle)));
    assert!(
        left(&world).is_some_and(|now| now < stood),
        "the tile of a slides away"
    );
    world.deliver_one_frame(changed(settled("b")));
    world.play(Duration::from_secs(1));
    world.settle();

    assert_eq!(
        world
            .automate("state", serde_json::json!({"of": "window"}))
            .unwrap()["view"],
        "Home"
    );
    assert_eq!(left(&world), None, "the tile of a is gone");
}

#[test]
fn retrying_a_failed_launch_stays_on_its_tile_while_another_turn_waits() {
    let launching = |step: &str| Session {
        launch: Some(SessionLaunch {
            steps: vec![LaunchStep {
                kind: attn_protocol::LaunchStepKind::Terminal,
                label: "Start Claude Code".into(),
                state: attn_protocol::LaunchStepState::from_wire(step),
                ..LaunchStep::default()
            }],
            ..SessionLaunch::default()
        }),
        ..session("a", "launching")
    };
    let failed = |opened_minutes_ago| Session {
        turn_owed: Some(true),
        turn_opened_at: Some(ago(opened_minutes_ago)),
        ..launching("failed")
    };
    let (a, b) = (failed(30), turn("b", 20));
    let mut world =
        World::start(Daemon::scripted().state(queue(one_desktop(vec![a.clone(), b.clone()]))));
    world.gesture(|app| app.click(Target::key("queue-turn.a")));
    daemon_shows(&mut world, &[&a, &b], "a");

    world.gesture(|app| app.click(Target::key("launch.a.retry")));
    assert_eq!(sent_ids(&world, "retry_launch"), ["a"]);
    changes(&mut world, launching("failed"));
    changes(&mut world, launching("running"));
    assert_eq!(shown(&world), ["a"], "the retried launch stays on screen");

    changes(&mut world, failed(0));
    assert_eq!(shown(&world), ["a"], "also when it fails again");

    world.gesture(|app| app.key(chord(Action::SessionSettle)));
    changes(&mut world, launching("failed"));
    assert_eq!(shown(&world), ["a", "b"], "settling it moves on");
}

#[test]
fn the_settle_key_settles_the_turn_on_screen_and_moves_on_from_an_agent_with_none() {
    let (a, w) = (turn("a", 30), session("w1", "working"));
    let mut world =
        World::start(Daemon::scripted().state(queue(one_desktop(vec![a.clone(), w.clone()]))));
    world.gesture(|app| app.click(Target::key("queue-turn.a")));
    world.gesture(|app| app.key(chord(Action::SessionSettle)));
    assert_eq!(sent_ids(&world, "settle_turn"), ["a"]);

    daemon_shows(&mut world, &[&a, &w], "w1");
    world.gesture(|app| app.key(chord(Action::SessionSettle)));
    assert_eq!(sent_ids(&world, "settle_turn"), ["a"]);
    assert_eq!(
        shown(&world),
        ["a", "a"],
        "a settled agent moves on to the head of the queue"
    );
}

#[test]
fn the_priority_key_puts_the_agent_on_screen_ahead_of_the_other_turns_and_back() {
    let a = turn("a", 30);
    let mut world = World::start(Daemon::scripted().state(queue(one_desktop(vec![a.clone()]))));
    world.gesture(|app| app.click(Target::key("queue-turn.a")));
    assert!(
        world
            .screen()
            .find(Target::key("queue-turn.a.priority"))
            .is_none()
    );

    world.gesture(|app| app.key(chord(Action::SessionPriority)));
    changes(
        &mut world,
        Session {
            priority: Some(true),
            ..a.clone()
        },
    );
    assert_eq!(
        world
            .screen()
            .find(Target::key("queue-turn.a.priority"))
            .and_then(|n| n.name),
        Some("Priority".into())
    );
    world.gesture(|app| app.key(chord(Action::SessionPriority)));
    changes(
        &mut world,
        Session {
            priority: Some(false),
            ..a
        },
    );
    assert!(
        world
            .screen()
            .find(Target::key("queue-turn.a.priority"))
            .is_none()
    );

    let sent: Vec<_> = world
        .daemon
        .sent_of("set_session_priority")
        .iter()
        .map(|m| m["priority"].clone())
        .collect();
    assert_eq!(sent, [true, false]);
}

fn untils(world: &World, cmd: &str) -> Vec<(String, String)> {
    world
        .daemon
        .sent_of(cmd)
        .iter()
        .map(|m| {
            (
                m["session_id"].as_str().unwrap_or_default().to_owned(),
                m["until"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

#[test]
fn a_row_snoozes_its_agent_for_the_time_the_menu_shows() {
    let mut world = World::start(Daemon::scripted().state(the_queue()));

    world.gesture(|app| app.click(Target::role("button").name("Snooze t-old")));
    let menu = world
        .screen()
        .get(Target::role("menu").name("Snooze t-old"));
    assert_eq!(menu.key.as_deref(), Some("snooze.menu.snooze-menu"));
    let choices: Vec<_> = world
        .screen()
        .all(Target::role("menu-item"))
        .into_iter()
        .filter_map(|n| n.name)
        .collect();
    assert_eq!(
        choices,
        [
            "For 30 minutes",
            "For an hour",
            "For 2 hours",
            "For 4 hours",
            "For 8 hours",
            "Until tomorrow",
            "Until Saturday",
            "Until Monday",
            "Wait until…",
        ]
    );

    world.gesture(|app| app.click(Target::role("menu-item").name("For an hour")));

    assert_eq!(
        untils(&world, "snooze_turn"),
        [("t-old".to_owned(), "2026-11-12T10:00:00.000Z".to_owned())]
    );
    assert!(world.screen().find(Target::role("menu")).is_none());
    assert!(shown(&world).is_empty());
}

#[test]
fn the_snooze_menu_holds_every_shortcut_until_it_closes() {
    let mut world = World::start(Daemon::scripted().state(the_queue()));
    world.gesture(|app| app.click(Target::role("button").name("Snooze t-old")));
    let sent = world.daemon.sent().len();

    for action in [
        Action::SessionNew,
        Action::UiCommandPalette,
        Action::SessionSnooze,
        Action::AppQuit,
    ] {
        assert!(
            !world.press_menu_key(chord(action.clone())),
            "{} reached the menu bar",
            action.id()
        );
    }

    assert_eq!(world.daemon.sent().len(), sent);
    assert_eq!(
        world
            .screen()
            .all(Target::role("menu"))
            .into_iter()
            .filter_map(|n| n.name)
            .collect::<Vec<_>>(),
        ["Snooze t-old"]
    );
    assert!(world.screen().find(Target::role("dialog")).is_none());
    world.gesture(|app| app.key(plain(rune::Key::Escape)));
    assert!(world.screen().find(Target::role("menu")).is_none());
}

pub(super) fn plain(key: rune::Key) -> rune::KeyEvent {
    rune::KeyEvent {
        key,
        mods: rune::Mods::default(),
    }
}

fn settling(id: &str, minutes_ahead: i64) -> Session {
    Session {
        auto_settle_fires_at: Some(ago(-minutes_ahead)),
        ..turn(id, 5)
    }
}

#[test]
fn the_cancel_countdown_key_stops_the_countdowns_on_screen_or_keeps_the_next_turn_of_the_agent_shown()
 {
    let mut world = World::start(with_home_switching(
        Daemon::scripted(),
        from_home(one_desktop(vec![settling("a", 1), turn("b", 5)])),
    ));
    world.gesture(|app| app.key(chord(Action::SessionCancelCountdown)));
    assert!(
        sent_ids(&world, "cancel_countdown").is_empty(),
        "nothing is on screen at home"
    );

    changes(&mut world, turn("a", 5));
    world.gesture(|app| app.click(Target::key("sidebar.desktop.d1")));
    changes(&mut world, settling("a", 1));
    world.gesture(|app| app.key(chord(Action::SessionCancelCountdown)));
    assert_eq!(sent_ids(&world, "cancel_countdown"), ["a"]);

    changes(&mut world, turn("a", 5));
    world.gesture(|app| app.key(chord(Action::SessionCancelCountdown)));
    assert_eq!(
        sent_ids(&world, "cancel_countdown"),
        ["a", "a"],
        "with nothing counting, the agent shown keeps its next turn"
    );
}

fn actions_for(world: &mut World, row: &str) {
    world.gesture(|app| app.click(Target::key(format!("{row}.actions"))));
}

#[test]
fn a_row_s_actions_menu_marks_priority_reloads_and_closes_the_agent() {
    let mut world = World::start(Daemon::scripted().state(the_queue()));
    world.gesture(|app| app.click(Target::key("queue.agents-toggle")));
    for row in [
        "sidebar.crew.session.chief",
        "queue-turn.t-old",
        "queue-settled.w1",
        "queue-snoozed.s1",
    ] {
        assert!(
            world
                .screen()
                .find(Target::key(format!("{row}.actions")))
                .is_some(),
            "{row}"
        );
    }

    actions_for(&mut world, "queue-turn.t-old");
    assert!(
        world
            .screen()
            .find(Target::role("menu").name("Actions for t-old"))
            .is_some()
    );
    world.gesture(|app| app.click(Target::key("session.menu.priority")));
    let priority = world.daemon.sent_of("set_session_priority");
    assert_eq!(
        (
            priority[0]["session_id"].as_str(),
            priority[0]["priority"].as_bool()
        ),
        (Some("t-old"), Some(true))
    );
    assert!(world.screen().find(Target::role("menu")).is_none());

    actions_for(&mut world, "queue-turn.t-old");
    world.gesture(|app| app.click(Target::key("session.menu.reload")));
    let reload = &world.daemon.sent_of("reload_session")[0];
    assert_eq!(
        (
            reload["id"].as_str(),
            reload["cols"].as_i64(),
            reload["rows"].as_i64()
        ),
        (Some("t-old"), Some(80), Some(24)),
        "an agent with no terminal on screen reloads at the size the daemon can restart it in"
    );

    actions_for(&mut world, "queue-turn.t-new");
    world.gesture(|app| app.click(Target::key("session.menu.close")));
    let closed: Vec<_> = world
        .daemon
        .sent_of("unregister")
        .iter()
        .map(|m| m["id"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(closed, ["t-new"]);
}

#[test]
fn session_menu_phones_notifications_sets_mutes_and_resets_bell() {
    let mut state = queue(one_desktop(vec![session("t-old", "idle")]));
    state
        .settings
        .get_or_insert_with(Default::default)
        .insert("phone_access_enabled".into(), "true".into());
    let profile_id = state
        .sessions
        .as_ref()
        .unwrap()
        .iter()
        .find(|s| s.id.as_str() == "t-old")
        .unwrap()
        .profile_id
        .clone();
    let daemon = Daemon::scripted().state(state);
    daemon.on("phones_get", |_| {
        attn_testkit::message(attn_protocol::PhonesUpdatedMessage {
            link: attn_protocol::PhoneLink {
                state: attn_protocol::PhoneLinkState::Connected,
                cloud_url: "https://cloud.attn.codes".into(),
                ..attn_protocol::PhoneLink::default()
            },
            ..attn_protocol::PhonesUpdatedMessage::new()
        })
    });
    daemon.on("session_push_bell_set", |_| {
        attn_testkit::message(attn_protocol::SessionPushBellSetResultMessage {
            success: true,
            ..attn_protocol::SessionPushBellSetResultMessage::new()
        })
    });
    daemon.on("session_push_bell_clear", |_| {
        attn_testkit::message(attn_protocol::SessionPushBellClearResultMessage {
            success: true,
            ..attn_protocol::SessionPushBellClearResultMessage::new()
        })
    });
    let mut world = World::start(daemon);
    world.gesture(|app| app.click(Target::key("queue.agents-toggle")));

    actions_for(&mut world, "queue-settled.t-old");
    assert!(
        world
            .screen()
            .find(Target::key("session.menu.phones"))
            .is_none(),
        "Phone notifications is hidden when no phone is paired and no override is active"
    );
    world.gesture(|app| app.key(rune::Key::Escape.into()));

    world.daemon.emit(attn_protocol::PhonesUpdatedMessage {
        link: attn_protocol::PhoneLink {
            state: attn_protocol::PhoneLinkState::Connected,
            cloud_url: "https://cloud.attn.codes".into(),
            ..attn_protocol::PhoneLink::default()
        },
        pairings: vec![attn_protocol::PhonePairing {
            device_id: "phone-1".into(),
            profile_id,
            name: "iPhone".into(),
            created_at: "2026-11-02T10:00:00Z".into(),
            last_seen_at: "2026-11-02T10:00:00Z".into(),
            connected: true,
            ..attn_protocol::PhonePairing::default()
        }],
        ..attn_protocol::PhonesUpdatedMessage::new()
    });
    world.settle();

    actions_for(&mut world, "queue-settled.t-old");
    world.gesture(|app| app.click(Target::key("session.menu.phones")));
    assert!(
        world
            .screen()
            .find(Target::key("session.menu.phones.reset"))
            .is_none()
    );
    world.gesture(|app| app.click(Target::key("session.menu.phones.back")));
    assert!(
        world
            .screen()
            .find(Target::key("session.menu.phones"))
            .is_some()
    );

    world.gesture(|app| app.click(Target::key("session.menu.phones")));
    world.gesture(|app| app.click(Target::key("session.menu.phones.attention")));
    let sets = world.daemon.sent_of("session_push_bell_set");
    assert_eq!(sets.len(), 1);
    assert_eq!(sets[0]["session_id"], "t-old");
    assert_eq!(sets[0]["level"], "attention");
    assert!(sets[0].get("until").is_none());

    actions_for(&mut world, "queue-settled.t-old");
    world.gesture(|app| app.click(Target::key("session.menu.phones")));
    world.gesture(|app| app.click(Target::key("session.menu.phones.mute-1h")));
    let sets = world.daemon.sent_of("session_push_bell_set");
    assert_eq!(sets.len(), 2);
    assert_eq!(sets[1]["level"], "none");
    assert!(sets[1]["until"].as_str().is_some_and(|u| u.ends_with('Z')));

    let mut muted = session("t-old", "idle");
    muted.push_bell = Some(attn_protocol::SessionPushBell {
        level: attn_protocol::PhonePushLevel::None,
        until: None,
    });
    changes(&mut world, muted);

    actions_for(&mut world, "queue-settled.t-old");
    world.gesture(|app| app.click(Target::key("session.menu.phones")));
    world.gesture(|app| app.click(Target::key("session.menu.phones.reset")));
    let clears = world.daemon.sent_of("session_push_bell_clear");
    assert_eq!(clears.len(), 1);
    assert_eq!(clears[0]["session_id"], "t-old");
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_close_or_reload_the_daemon_refuses_shows_its_reason_in_the_notice() {
    let mut world = World::start(
        Daemon::scripted().state(queue(one_desktop(vec![turn("a", 30), turn("b", 20)]))),
    );
    world.daemon.on("unregister", |_| {
        serde_json::json!({
            "event": "command_error",
            "cmd": "unregister",
            "success": false,
            "error": "session a is running a delegation",
        })
    });
    world.daemon.on("reload_session", |r| {
        serde_json::json!({
            "event": "reload_session_result",
            "id": r["id"],
            "success": false,
            "error": "the harness is not installed",
        })
    });
    let notice = |world: &World| {
        world
            .screen()
            .find(Target::key("notice.text"))
            .and_then(|n| n.name)
    };

    actions_for(&mut world, "queue-turn.a");
    world.gesture(|app| app.click(Target::key("session.menu.close")));
    world.settle();
    assert_eq!(
        notice(&world).as_deref(),
        Some("Could not close that session: session a is running a delegation")
    );

    actions_for(&mut world, "queue-turn.b");
    world.gesture(|app| app.click(Target::key("session.menu.reload")));
    world.settle();
    assert_eq!(
        notice(&world).as_deref(),
        Some("Failed to reload session: the harness is not installed")
    );

    world.daemon.refuse_connections(true);
    world.daemon.disconnect();
    world.settle();
    actions_for(&mut world, "queue-turn.b");
    world.gesture(|app| app.click(Target::key("session.menu.close")));
    assert_eq!(
        notice(&world).as_deref(),
        Some("Could not close that session: not connected to the daemon")
    );
}

#[test]
fn renaming_an_agent_while_a_reload_is_in_flight_delivers_each_result_to_its_own_waiter() {
    let mut world = World::start(
        Daemon::scripted().state(queue(one_desktop(vec![turn("a", 30), turn("b", 20)]))),
    );
    world.daemon.on("reload_session", |_| ());
    world.daemon.on("rename_session", |_| ());
    let notice = |world: &World| {
        world
            .screen()
            .find(Target::key("notice.text"))
            .and_then(|n| n.name)
    };

    actions_for(&mut world, "queue-turn.b");
    world.gesture(|app| app.click(Target::key("session.menu.reload")));
    world.settle();
    assert_eq!(world.daemon.sent_of("reload_session").len(), 1);

    actions_for(&mut world, "queue-turn.b");
    world.gesture(|app| app.click(Target::key("session.menu.rename")));
    world.settle();
    world.gesture(|app| app.type_text("Renamed"));
    world.gesture(|app| app.click(Target::key("session.rename.save")));
    world.settle();
    assert_eq!(world.daemon.sent_of("rename_session").len(), 1);

    world.daemon.emit(attn_protocol::RenameResultMessage {
        id: attn_protocol::SessionID::new("b"),
        success: true,
        ..attn_protocol::RenameResultMessage::new()
    });
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("session.rename.field"))
            .is_none(),
        "rename_result must close the rename popover rather than going to the reload waiter"
    );

    world.daemon.emit(serde_json::json!({
        "event": "reload_session_result",
        "id": "b",
        "success": false,
        "error": "the harness is not installed",
    }));
    world.settle();
    assert_eq!(
        notice(&world).as_deref(),
        Some("Failed to reload session: the harness is not installed"),
        "failed reload_session_result must still reach the reload waiter after rename_result"
    );
}

#[test]
fn the_close_key_on_the_agent_on_screen_opens_the_next_turn_and_gives_it_the_keyboard() {
    let (a, b, c) = (turn("a", 30), turn("b", 20), session("c", "working"));
    let mut world = World::start(Daemon::scripted().state(queue(one_desktop(vec![
        a.clone(),
        b.clone(),
        c.clone(),
    ]))));
    world.gesture(|app| app.click(Target::key("queue-turn.a")));
    daemon_shows(&mut world, &[&a, &b, &c], "a");

    world.gesture(|app| app.key(chord(Action::SessionClose)));
    assert_eq!(world.daemon.sent_of("desktop_close_tile").len(), 1);
    daemon_shows(&mut world, &[&c, &b], "c");
    world.daemon.emit(SessionUnregisteredMessage {
        session: a,
        ..SessionUnregisteredMessage::new()
    });
    tile_close_succeeded(&mut world, Some("a"));
    assert_eq!(shown(&world), ["a", "b"]);

    let mut arrangement = one_desktop(vec![c, b]);
    let desktop = &mut arrangement.desktops.as_mut().expect("the desktop")[0];
    for pane in &mut desktop.panes {
        pane.runtime_id = attn_protocol::TerminalID::new(format!("r-{}", pane.session_id));
    }
    desktop.active_pane_id = "p1".into();
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: arrangement.profiles.unwrap().remove(0),
        desktops: arrangement.desktops.unwrap(),
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    world.gesture(|app| app.type_text("x"));
    let input = world.daemon.sent_of("pty_input");
    assert_eq!(input.len(), 1);
    assert_eq!(input[0]["id"], "r-b");
    assert_eq!(input[0]["data"], "x");
}

#[test]
fn a_crew_member_is_protected_from_closing_and_the_chief_offers_no_close() {
    let mut world = World::start(Daemon::scripted().state(the_queue()));

    actions_for(&mut world, "sidebar.crew.session.chief");
    assert!(
        world
            .screen()
            .find(Target::key("session.menu.close"))
            .is_none()
    );
    world.gesture(|app| app.key(plain(rune::Key::Escape)));

    let mut world = World::start(
        Daemon::scripted().state(queue(one_desktop(vec![crew("mate", "mate", false)]))),
    );
    actions_for(&mut world, "sidebar.crew.session.mate");
    world.gesture(|app| app.click(Target::key("session.menu.close")));
    assert!(world.daemon.sent_of("unregister").is_empty());
    assert_eq!(
        world
            .screen()
            .find(Target::key("notice.text"))
            .and_then(|n| n.name)
            .as_deref(),
        Some("mate is protected — ask mate to close to end its session.")
    );
}

fn focused(world: &World) -> Option<String> {
    world.screen().focused().and_then(|n| n.key)
}

/// Where the keyboard is: the row the arrows reached while the queue list holds it, or the
/// focused element.
fn reached(world: &World) -> Option<String> {
    let focused = focused(world);
    if focused.as_deref() != Some("sidebar.queue") {
        return focused;
    }
    let shown = world
        .screen()
        .descendants(Target::key("sidebar.queue"))
        .into_iter()
        .find(|n| n.is("selected"))
        .and_then(|n| n.key);
    assert_eq!(
        world.screen().active_option().and_then(|n| n.key),
        shown,
        "the list names its reached row to a screen reader"
    );
    shown
}

#[test]
fn the_arrows_walk_every_row_from_the_filter_and_wrap_and_return_opens_the_row() {
    let mut world = World::start(Daemon::scripted().state(the_queue()));
    world.gesture(|app| app.key(chord(Action::SidebarAgentList)));
    let mut walk = |key| {
        world.gesture(|app| app.key(plain(key)));
        reached(&world).unwrap_or_default()
    };

    let down: Vec<String> = (0..6).map(|_| walk(rune::Key::Down)).collect();
    assert_eq!(
        down,
        [
            "queue-turn.t-old",
            "queue-turn.t-new",
            "queue-settled.chief",
            "queue-settled.w1",
            "queue-snoozed.s1",
            "queue-turn.t-old",
        ]
    );
    assert_eq!(walk(rune::Key::Up), "queue-snoozed.s1");

    world.gesture(|app| app.key(plain(rune::Key::Enter)));
    assert_eq!(shown(&world), ["s1"]);
}

#[test]
fn the_settle_priority_and_snooze_keys_act_on_the_focused_row_and_not_the_agent_on_screen() {
    let mut world = World::start(Daemon::scripted().state(queue(one_desktop(vec![
        turn("a", 60),
        turn("b", 30),
        turn("c", 5),
    ]))));
    world.gesture(|app| app.click(Target::key("queue-turn.c")));
    world.gesture(|app| app.key(chord(Action::SidebarAgentList)));
    world.gesture(|app| app.key(plain(rune::Key::Down)));
    world.gesture(|app| app.key(plain(rune::Key::Down)));
    assert_eq!(reached(&world).as_deref(), Some("queue-turn.b"));

    world.gesture(|app| app.key(chord(Action::SessionSettle)));
    world.gesture(|app| app.key(chord(Action::SessionPriority)));
    assert_eq!(
        reached(&world).as_deref(),
        Some("queue-turn.b"),
        "a chord leaves the row the keyboard"
    );
    assert_eq!(
        world
            .screen()
            .get(Target::key("queue.filter.field"))
            .value
            .unwrap_or_default(),
        "",
        "a chord types nothing into the filter"
    );
    world.gesture(|app| app.key(chord(Action::SessionSnooze)));

    assert_eq!(sent_ids(&world, "settle_turn"), ["b"]);
    assert_eq!(sent_ids(&world, "set_session_priority"), ["b"]);
    assert!(
        world
            .screen()
            .find(Target::role("menu").name("Snooze b"))
            .is_some()
    );
    assert_eq!(shown(&world), ["c"]);
    world.gesture(|app| app.key(plain(rune::Key::Escape)));
    assert_eq!(reached(&world).as_deref(), Some("queue-turn.b"));
    world.advance(Duration::from_secs(1));
    assert!(
        !world.runtime().animating,
        "the closed menu has faded and nothing else moves"
    );
}

#[test]
fn opening_an_agent_from_its_row_hands_the_keyboard_to_its_terminal() {
    let with_terminals = |active: &str| {
        let mut message = queue(one_desktop(vec![turn("a", 60), turn("b", 30)]));
        let desktops = message.desktops.as_mut().expect("one desktop");
        for pane in desktops.iter_mut().flat_map(|d| &mut d.panes) {
            pane.runtime_id = attn_protocol::TerminalID::new(format!("r-{}", pane.session_id));
        }
        desktops[0].active_pane_id = active.into();
        message
    };
    let mut world = World::start(Daemon::scripted().state(with_terminals("p0")));

    world.gesture(|app| app.click(Target::key("queue-turn.b")));
    let shown = with_terminals("p1");
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: shown.profiles.expect("a profile").remove(0),
        desktops: shown.desktops.expect("one desktop"),
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    world.gesture(|app| app.type_text("x"));

    let typed: Vec<(String, String)> = world
        .daemon
        .sent_of("pty_input")
        .iter()
        .map(|m| {
            let field = |name: &str| m[name].as_str().unwrap_or_default().to_owned();
            (field("id"), field("data"))
        })
        .collect();
    assert_eq!(typed, [("r-b".to_owned(), "x".to_owned())]);
    assert_eq!(
        reached(&world).as_deref(),
        Some("terminal.r-b"),
        "the list lets go of the keyboard"
    );
}

#[test]
fn a_show_the_daemon_refuses_says_why_and_leaves_the_window_where_it_was() {
    let with_terminals = |active: &str| {
        let mut message = queue(one_desktop(vec![turn("a", 60), turn("b", 30)]));
        let desktops = message.desktops.as_mut().expect("one desktop");
        for pane in desktops.iter_mut().flat_map(|d| &mut d.panes) {
            pane.runtime_id = attn_protocol::TerminalID::new(format!("r-{}", pane.session_id));
        }
        desktops[0].active_pane_id = active.into();
        desktops.insert(0, home_desktop());
        message.profiles.as_mut().unwrap()[0].current_desktop_id = "work/home".into();
        message
    };
    let initial = with_terminals("p0");
    let desktops_saved = initial.desktops.clone().unwrap();
    let profile_saved = initial.profiles.clone().unwrap()[0].clone();
    let mut world = World::start(with_home_switching(Daemon::scripted(), initial));
    let answer = move |r: &serde_json::Value, refused: bool| {
        let result = serde_json::json!({
            "event": "profile_action_result",
            "request_id": r["request_id"],
            "action": "desktop_show_session",
            "success": !refused,
            "error": if refused { "the daemon is shutting down" } else { "" },
        });
        if refused {
            vec![result]
        } else {
            let mut profile = profile_saved.clone();
            profile.current_desktop_id = "d1".into();
            vec![
                attn_testkit::message(ProfileArrangementChangedMessage {
                    profile,
                    desktops: desktops_saved.clone(),
                    ..ProfileArrangementChangedMessage::new()
                }),
                result,
            ]
        }
    };
    let answer_for_on = answer.clone();
    world.daemon.on("desktop_show_session", move |r| {
        answer_for_on(r, r["session_id"] == "b")
    });
    let notice = |world: &World| {
        world
            .screen()
            .find(Target::key("notice.text"))
            .and_then(|n| n.name)
    };
    let home = |world: &mut World| {
        world
            .automate("state", serde_json::json!({"of": "window"}))
            .unwrap()["view"]
            == "Home"
    };
    assert!(home(&mut world));

    world.gesture(|app| app.click(Target::key("queue-turn.b")));
    world.settle();
    assert_eq!(
        notice(&world).as_deref(),
        Some("Could not show that agent: the daemon is shutting down")
    );
    assert!(home(&mut world), "a show refused from home goes back home");

    world.gesture(|app| app.click(Target::key("queue-turn.a")));
    world.settle();
    world.gesture(|app| app.click(Target::key("queue-turn.b")));
    world.settle();
    assert!(!home(&mut world));
    world.gesture(|app| app.type_text("x"));
    let typed: Vec<String> = world
        .daemon
        .sent_of("pty_input")
        .iter()
        .map(|m| m["id"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(
        typed,
        ["r-a"],
        "the keyboard goes back to the agent on screen"
    );

    world.gesture(|app| app.key(chord(Action::SessionGoToDashboard)));
    assert!(home(&mut world));
    world.daemon.answer_in_turn(
        "desktop_show_session",
        [attn_testkit::Answer::Hold, attn_testkit::Answer::Hold],
    );
    world.gesture(|app| app.click(Target::key("queue-turn.b")));
    world.gesture(|app| app.click(Target::key("queue-turn.a")));
    let asked = world.daemon.sent_of("desktop_show_session");
    let (b, a) = (&asked[asked.len() - 2], &asked[asked.len() - 1]);
    for msg in answer(a, false) {
        world.daemon.reply_to(a, msg);
    }
    for msg in answer(b, true) {
        world.daemon.reply_to(b, msg);
    }
    world.settle();
    assert!(
        !home(&mut world),
        "a refusal that arrives after a later show leaves that show alone"
    );
}

#[test]
fn an_arrow_held_with_a_modifier_is_left_to_the_shortcut_layer_on_the_filter_and_a_row() {
    let mut world = World::start(Daemon::scripted().state(the_queue()));
    world.gesture(|app| app.key(chord(Action::SidebarAgentList)));
    let alt_down = || rune::KeyEvent {
        key: rune::Key::Down,
        mods: rune::Mods {
            alt: true,
            ..rune::Mods::default()
        },
    };

    world.gesture(|app| app.key(alt_down()));
    assert_eq!(reached(&world).as_deref(), Some("queue.filter.field"));
    world.gesture(|app| app.key(plain(rune::Key::Down)));
    world.gesture(|app| app.key(alt_down()));
    assert_eq!(reached(&world).as_deref(), Some("queue-turn.t-old"));
}

#[test]
fn in_a_long_queue_the_filter_and_the_arrows_reach_rows_the_list_has_not_built_and_wrap() {
    let mut sessions: Vec<Session> = (0..120)
        .map(|i| turn(&format!("t{i:03}"), 1000 - i))
        .collect();
    sessions.push(session("w1", "working"));
    let mut world = World::start(Daemon::scripted().state(queue(one_desktop(sessions))));
    world.gesture(|app| app.key(chord(Action::SidebarAgentList)));
    world.advance(Duration::from_secs(1));
    assert_eq!(reached(&world).as_deref(), Some("queue.filter.field"));

    world.gesture(|app| app.key(plain(rune::Key::Up)));
    world.advance(Duration::from_secs(1));
    assert_eq!(reached(&world).as_deref(), Some("queue-settled.w1"));
    world.gesture(|app| app.key(plain(rune::Key::Down)));
    world.advance(Duration::from_secs(1));
    assert_eq!(reached(&world).as_deref(), Some("queue-turn.t000"));
    world.gesture(|app| app.key(plain(rune::Key::Up)));
    world.advance(Duration::from_secs(1));
    assert_eq!(reached(&world).as_deref(), Some("queue-settled.w1"));
}

#[test]
fn escape_on_a_row_with_the_list_closed_gives_the_keyboard_back_to_the_agent_on_screen() {
    let mut world = World::start(
        Daemon::scripted().state(queue(one_desktop(vec![turn("a", 60), turn("b", 30)]))),
    );
    world.gesture(|app| app.click(Target::key("queue-turn.b")));
    world.gesture(|app| app.key(chord(Action::SidebarAgentList)));
    world.gesture(|app| app.key(plain(rune::Key::Down)));
    world.gesture(|app| app.key(chord(Action::SidebarAgentList)));
    assert_eq!(reached(&world).as_deref(), Some("queue-turn.a"));

    world.gesture(|app| app.key(plain(rune::Key::Escape)));

    assert_eq!(reached(&world), None);
    assert_eq!(shown(&world), ["b"]);
}

#[test]
fn the_queue_moving_on_by_itself_leaves_the_keyboard_in_the_filter_being_typed_in() {
    let mut world = World::start(Daemon::scripted().state(queue(one_desktop(vec![
        turn("a", 30),
        turn("b", 20),
        session("w1", "working"),
    ]))));
    world.gesture(|app| app.click(Target::key("queue-turn.a")));
    world.gesture(|app| app.key(chord(Action::SidebarAgentList)));
    world.gesture(|app| app.type_text("w"));

    changes(&mut world, settled("a"));

    assert_eq!(shown(&world), ["a", "b"], "the next turn opens");
    assert_eq!(reached(&world).as_deref(), Some("queue.filter.field"));
}

#[test]
fn the_reached_row_follows_its_agent_when_a_settle_moves_it_to_another_band() {
    let mut world = World::start(Daemon::scripted().state(queue(one_desktop(vec![
        turn("a", 60),
        turn("b", 30),
        turn("c", 5),
    ]))));
    world.gesture(|app| app.click(Target::key("queue-turn.c")));
    world.gesture(|app| app.key(chord(Action::SidebarAgentList)));
    world.gesture(|app| app.key(plain(rune::Key::Down)));
    world.gesture(|app| app.key(plain(rune::Key::Down)));

    world.gesture(|app| app.key(chord(Action::SessionSettle)));
    changes(&mut world, settled("b"));

    assert_eq!(sent_ids(&world, "settle_turn"), ["b"]);
    assert_eq!(reached(&world).as_deref(), Some("queue-settled.b"));
    world.gesture(|app| app.key(chord(Action::SessionPriority)));
    assert_eq!(sent_ids(&world, "set_session_priority"), ["b"]);
    world.gesture(|app| app.key(plain(rune::Key::Up)));
    assert_eq!(reached(&world).as_deref(), Some("queue-turn.c"));
}

fn with_hidden_turn(settings: &[(&str, &str)]) -> (InitialStateMessage, Session, Session) {
    let s1 = turn("s1", 60);
    let h1 = Session {
        hidden: Some(true),
        ..turn("h1", 120)
    };
    let mut message = queue(one_desktop(vec![s1.clone()]));
    message.sessions.as_mut().unwrap().push(h1.clone());
    let kept = message.settings.as_mut().unwrap();
    for (key, value) in settings {
        kept.insert((*key).into(), (*value).into());
    }
    (message, s1, h1)
}

#[test]
fn a_hidden_agent_chosen_from_the_queue_takes_the_keyboard_once_its_tile_lands() {
    let (message, s1, h1) = with_hidden_turn(&[]);
    let mut world = World::start(Daemon::scripted().state(message));
    world.gesture(|app| app.click(Target::key("queue-turn.h1")));
    let panes = [&s1, &h1]
        .iter()
        .enumerate()
        .map(|(i, s)| DesktopPane {
            runtime_id: attn_protocol::TerminalID::new(format!("rt-{}", s.id)),
            ..pane("d1", &format!("p{i}"), s.id.as_str())
        })
        .collect();
    let mut d1 = slotted(desktop("d1", "a", "", panes), 1);
    d1.active_pane_id = "p1".into();
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: "d1".into(),
            ..Profile::default()
        },
        desktops: vec![home_desktop(), d1],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    world.gesture(|app| app.type_text("y"));
    let sent = world.daemon.sent_of("pty_input");
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["id"], "rt-h1");
}

#[test]
fn an_agent_joins_its_root_runs_queue_and_the_automations_queue_s_desktops_stay_out_of_the_extras()
{
    let direct_run = Session {
        automations_queue: Some(true),
        automation: Some(AutomationProvenance {
            definition_id: 7,
            definition_name: "Review main".into(),
            run_id: "r-review".into(),
            trigger_type: "manual".into(),
            ..AutomationProvenance::default()
        }),
        ..turn("auto-root", 30)
    };
    let finished_run = Session {
        automations_queue: Some(true),
        automation: Some(AutomationProvenance {
            definition_id: 7,
            definition_name: "Review main".into(),
            run_id: "r-old".into(),
            trigger_type: "manual".into(),
            ..AutomationProvenance::default()
        }),
        state_since: ago(60),
        ..session("auto-done", "idle")
    };
    let delegate = Session {
        automations_queue: Some(true),
        dispatcher_session_id: Some(attn_protocol::SessionID::new("auto-root")),
        ..turn("auto-delegate", 10)
    };
    let joining_run = Session {
        automation: Some(AutomationProvenance {
            definition_id: 8,
            definition_name: "Sheriff".into(),
            run_id: "r-sheriff".into(),
            trigger_type: "manual".into(),
            ..AutomationProvenance::default()
        }),
        ..turn("joining-run", 20)
    };
    let joining_delegate = Session {
        dispatcher_session_id: Some(attn_protocol::SessionID::new("joining-run")),
        ..turn("joining-delegate", 15)
    };
    let mut ephemeral = desktop("d-eph", "d", "Launch", vec![]);
    ephemeral.ephemeral = Some(true);
    let crew_home = desktop("d-crew", "e", "Chief", vec![]);
    let extra_user = desktop("d-extra", "f", "Scratch", vec![]);
    let auto_desk = desktop(
        "d-auto",
        "b",
        "Review main",
        vec![
            pane("d-auto", "p-root", "auto-root"),
            pane("d-auto", "p-done", "auto-done"),
        ],
    );
    let mut message = queue(state(
        vec![
            direct_run,
            finished_run,
            delegate,
            joining_run,
            joining_delegate,
        ],
        vec![
            slotted(
                desktop(
                    "d1",
                    "a",
                    "Work",
                    vec![
                        pane("d1", "p-del", "auto-delegate"),
                        pane("d1", "p-join", "joining-run"),
                        pane("d1", "p-join-del", "joining-delegate"),
                    ],
                ),
                1,
            ),
            auto_desk,
            ephemeral,
            crew_home,
            extra_user,
        ],
    ));
    message.crew = Some(vec![attn_protocol::CrewMember {
        id: "chief".into(),
        name: "Chief".into(),
        chief: Some(true),
        profile_id: ProfileID::new("work"),
        revision: 1,
        resolved_agent: "claude".into(),
        launch_desktop: Some(attn_protocol::LaunchDesktopSetting {
            desktop_id: Some("d-crew".into()),
            ..attn_protocol::LaunchDesktopSetting::default()
        }),
        ..attn_protocol::CrewMember::default()
    }]);

    let mut world = World::start(Daemon::scripted().state(message));
    assert!(
        world
            .screen()
            .find(Target::key("queue.waiting-well"))
            .is_some(),
        "owed turns sit inside the tonal waiting well"
    );
    let has = |world: &World, key: &str| world.screen().find(Target::key(key)).is_some();
    for (agent, in_queue) in [
        ("auto-root", false),
        ("auto-delegate", false),
        ("joining-run", true),
        ("joining-delegate", true),
    ] {
        assert_eq!(
            (
                has(&world, &format!("queue-turn.{agent}")),
                has(&world, &format!("queue-run.{agent}"))
            ),
            (in_queue, !in_queue),
            "{agent} waits in exactly one queue: the queue {in_queue}"
        );
    }
    assert!(
        world
            .screen()
            .find(Target::key("queue-run.auto-done"))
            .is_none()
    );
    assert!(
        world
            .screen()
            .find(Target::key("sidebar.automations.finished"))
            .is_some()
    );
    assert_eq!(
        name(&world, "queue.desktop-extras"),
        "1 more desktop without a shortcut",
        "automation, empty ephemeral, and empty crew desktops stay out of +N"
    );

    world.gesture(|app| app.click(Target::role("button").name("Collapse sidebar")));
    assert_eq!(
        name(&world, "queue-bar.desktop-extras"),
        "1 more desktop without a shortcut"
    );
    world.gesture(|app| app.click(Target::role("button").name("Show sidebar")));

    for agent in ["joining-run", "joining-delegate"] {
        changes(
            &mut world,
            Session {
                turn_owed: Some(false),
                state: attn_protocol::SessionState::Working,
                ..turn(agent, 10)
            },
        );
    }
    assert!(
        world
            .screen()
            .find(Target::key("queue.waiting-well"))
            .is_none(),
        "with nothing owed the waiting well dissolves"
    );
    assert_eq!(name(&world, "queue.waiting-head"), "Nothing owed");
}

#[test]
fn a_vanished_role_filter_is_pruned_and_does_not_resurrect_when_that_role_returns() {
    let mut world = World::start(Daemon::scripted().state(four_roles()));
    world.gesture(|app| app.click(Target::key("queue.chip.builders")));
    assert_eq!(chip_value(&world, "builders"), "selected");
    assert_eq!(name(&world, "queue.waiting-head"), "1 waiting");

    for session in [
        with_role_turn("bt", "builder", 10),
        with_role("b1", Some("builder"), "Builder"),
    ] {
        world.daemon.emit(SessionUnregisteredMessage {
            session,
            ..SessionUnregisteredMessage::new()
        });
    }
    world.settle();
    assert_eq!(chip_value(&world, "all"), "selected");
    assert_eq!(name(&world, "queue.waiting-head"), "1 waiting");
    assert!(lines(&world).contains(&"queue-turn.pt".to_owned()));

    let returned = with_role_turn("b2", "builder", 5);
    world.daemon.emit(SessionRegisteredMessage {
        session: returned,
        ..SessionRegisteredMessage::new()
    });
    let mut d1 = slotted(
        desktop(
            "d1",
            "a",
            "",
            vec![
                pane("d1", "p0", "pt"),
                pane("d1", "p1", "o1"),
                pane("d1", "p2", "plain"),
                pane("d1", "p3", "b2"),
            ],
        ),
        1,
    );
    d1.active_pane_id = "p0".into();
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: "d1".into(),
            ..Profile::default()
        },
        desktops: vec![home_desktop(), d1],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();

    assert_eq!(chip_value(&world, "all"), "selected");
    assert_eq!(chip_value(&world, "builders"), "");
    assert_eq!(name(&world, "queue.waiting-head"), "2 waiting");
    assert!(lines(&world).contains(&"queue-turn.pt".to_owned()));
    assert!(lines(&world).contains(&"queue-turn.b2".to_owned()));
}

#[test]
fn role_filters_do_not_leak_across_profiles() {
    let mut work_b = with_role_turn("wb", "builder", 10);
    work_b.profile_id = ProfileID::new("work");
    let mut work_p = with_role_turn("wp", "pathfinder", 20);
    work_p.profile_id = ProfileID::new("work");
    let mut personal_b = with_role_turn("pb", "builder", 10);
    personal_b.profile_id = ProfileID::new("personal");
    let mut personal_p = with_role_turn("pp", "pathfinder", 20);
    personal_p.profile_id = ProfileID::new("personal");
    let work_desktop = slotted(
        desktop(
            "d-work",
            "a",
            "Work",
            vec![pane("d-work", "p0", "wb"), pane("d-work", "p1", "wp")],
        ),
        1,
    );
    let mut personal_desktop = slotted(
        desktop(
            "d-personal",
            "a",
            "Personal",
            vec![
                pane("d-personal", "p2", "pb"),
                pane("d-personal", "p3", "pp"),
            ],
        ),
        1,
    );
    personal_desktop.profile_id = ProfileID::new("personal");
    let mut initial = queue(state(
        vec![work_b, work_p, personal_b, personal_p],
        vec![work_desktop.clone()],
    ));
    initial.profiles.as_mut().unwrap().push(Profile {
        id: ProfileID::new("personal"),
        name: "Personal".into(),
        current_desktop_id: "d-personal".into(),
        ..Profile::default()
    });
    let mut world = World::start(Daemon::scripted().state(initial));

    world.gesture(|app| app.click(Target::key("queue.chip.builders")));
    assert_eq!(chip_value(&world, "builders"), "selected");
    assert_eq!(name(&world, "queue.waiting-head"), "1 waiting");

    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new("personal"),
            name: "Personal".into(),
            current_desktop_id: "d-personal".into(),
            ..Profile::default()
        },
        desktops: vec![personal_desktop],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();

    assert_eq!(chip_value(&world, "all"), "selected");
    assert_eq!(chip_value(&world, "builders"), "");
    assert_eq!(name(&world, "queue.waiting-head"), "2 waiting");

    world.gesture(|app| app.click(Target::key("queue.chip.pathfinders")));
    assert_eq!(chip_value(&world, "pathfinders"), "selected");

    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: "d-work".into(),
            ..Profile::default()
        },
        desktops: vec![work_desktop],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();

    assert_eq!(chip_value(&world, "builders"), "selected");
    assert_eq!(chip_value(&world, "pathfinders"), "");
    assert_eq!(name(&world, "queue.waiting-head"), "1 waiting");
}

#[test]
fn selecting_every_present_role_chip_normalizes_to_all_and_restores_jump_hint() {
    let mut world = World::start(Daemon::scripted().state(queue(one_desktop(vec![
        with_role_turn("bt", "builder", 10),
        with_role_turn("pt", "pathfinder", 20),
    ]))));
    let jump_hint = keys_of(Action::SessionJumpToWaiting);
    let head_description = |world: &World| {
        world
            .screen()
            .get(Target::key("queue.waiting-head"))
            .description
            .clone()
            .unwrap_or_default()
    };

    assert!(head_description(&world).contains(&jump_hint));
    world.gesture(|app| app.click(Target::key("queue.chip.builders")));
    assert_eq!(chip_value(&world, "builders"), "selected");
    assert_eq!(chip_value(&world, "all"), "");
    assert!(!head_description(&world).contains(&jump_hint));

    world.gesture(|app| app.click(Target::key("queue.chip.pathfinders")));
    assert_eq!(chip_value(&world, "all"), "selected");
    assert_eq!(chip_value(&world, "builders"), "");
    assert_eq!(chip_value(&world, "pathfinders"), "");
    assert!(head_description(&world).contains(&jump_hint));
}
