use std::collections::BTreeMap;

use std::time::Duration;

use attn_app::{Action, Keymap};
use attn_protocol::{
    AutomationProvenance, Desktop, DesktopPane, InitialStateMessage, Profile,
    ProfileActionResultMessage, ProfileArrangementChangedMessage, Session, SessionAttention,
    SessionStateChangedMessage, SessionUnregisteredMessage,
};
use attn_testkit::{Daemon, Target, WALL_START_MS, World};

use super::MACOS_WINDOW_CONTROLS;

use super::sidebar::{chord, desktop, pane, session, state};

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

fn slotted(mut desktop: Desktop, slot: i64) -> Desktop {
    desktop.shortcut_slot = Some(slot);
    desktop
}

/// Every agent on one desktop, in the order given.
pub(super) fn one_desktop(sessions: Vec<Session>) -> InitialStateMessage {
    let panes = sessions
        .iter()
        .enumerate()
        .map(|(i, s)| pane("d1", &format!("p{i}"), &s.id))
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

/// The queue list's rows and headings top to bottom, by key (flattening the waiting well).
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
            Some(key) => out.push(key.to_owned()),
            None => {}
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
    assert_eq!(name(&world, "queue.agents-toggle"), "2 more agents");
    assert_eq!(name(&world, "queue.agents-counts"), "1 working · 1 snoozed");
}

#[test]
fn the_waiting_head_and_the_agent_list_toggle_say_what_they_do_and_their_keys() {
    let world = World::start(Daemon::scripted().state(the_queue()));
    let keymap = Keymap::from_setting(None, attn_testkit::platform());
    let keys =
        |action: &Action| keymap.label(keymap.binding(action).expect("the action has a key"));
    let screen = world.screen();

    for (rule, action, says) in [
        (
            "queue.waiting-head",
            Action::SessionJumpToWaiting,
            "Open the oldest turn",
        ),
        (
            "queue.agents-toggle",
            Action::SidebarAgentList,
            "Show every agent in this profile",
        ),
    ] {
        assert_eq!(
            screen.get(Target::key(rule)).description,
            Some(format!("{says} ({})", keys(&action)))
        );
    }
}

#[test]
fn the_waiting_head_and_the_jump_key_open_the_oldest_turn_and_say_so_when_nothing_is_owed() {
    let mut world = World::start(Daemon::scripted().state(the_queue()));

    world.gesture(|app| app.click(Target::key("queue.waiting-head")));
    world.gesture(|app| app.key(chord(Action::SessionJumpToWaiting)));

    assert_eq!(shown(&world), ["t-old", "t-old"]);
    assert!(world.screen().find(Target::key("tiles")).is_some());

    let mut world =
        World::start(Daemon::scripted().state(queue(one_desktop(vec![session("w1", "working")]))));
    assert_eq!(name(&world, "queue.waiting-head"), "Nothing owed");
    world.gesture(|app| app.click(Target::key("queue.waiting-head")));
    world.gesture(|app| app.key(chord(Action::SessionJumpToWaiting)));
    assert!(shown(&world).is_empty());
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
            state: "working".into(),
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
            "queue.rule.working",
            "queue-settled.w1",
            "queue.rule.snoozed",
            "queue-snoozed.s1",
        ]
    );
    assert_eq!(name(&world, "queue.rule.working"), "Working 1");
    assert_eq!(name(&world, "queue.rule.snoozed"), "Snoozed 1");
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
            "queue.rule.working",
            "queue.empty.working",
            "queue.rule.snoozed",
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
fn escape_in_the_filter_clears_it_then_closes_the_list() {
    let mut world = World::start(Daemon::scripted().state(the_queue()));
    world.gesture(|app| app.key(chord(Action::SidebarAgentList)));
    world.gesture(|app| app.type_text("zzz"));
    assert!(!lines(&world).contains(&"queue-settled.w1".to_owned()));

    world.gesture(|app| app.key(plain(rune::Key::Escape)));
    assert!(lines(&world).contains(&"queue-settled.w1".to_owned()));
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("queue.filter.field"),
        "the cleared filter keeps the keyboard"
    );

    world.gesture(|app| app.key(plain(rune::Key::Escape)));
    assert!(!lines(&world).contains(&"queue.filter".to_owned()));
    assert!(world.daemon.sent_of("pty_input").is_empty());
}

#[test]
fn a_turn_age_moves_on_when_it_would_read_differently_and_not_before() {
    let mut world = World::start(Daemon::scripted().state(the_queue()));
    let five_and_a_half_minutes = 29.5;

    assert_eq!(
        world.runtime().wake_deadline(),
        Some(five_and_a_half_minutes)
    );
    world.advance(Duration::from_millis(29_499));
    assert_eq!(name(&world, "queue-turn.t-new.age"), "5m");
    world.advance(Duration::from_millis(1));
    assert_eq!(name(&world, "queue-turn.t-new.age"), "6m");
    assert_eq!(world.runtime().wake_deadline(), Some(89.5));
}

#[test]
fn a_turn_age_reads_the_wall_clock_after_the_mac_slept() {
    let mut world = World::start(Daemon::scripted().state(the_queue()));
    assert_eq!(name(&world, "queue-turn.t-new.age"), "5m");

    world.sleep(Duration::from_secs(3 * 60 * 60));
    assert_eq!(name(&world, "queue-turn.t-new.age"), "5m");
    world.advance(Duration::from_millis(29_500));

    assert_eq!(name(&world, "queue-turn.t-new.age"), "3h");
}

#[test]
fn desktop_flow_shows_no_ages_and_never_wakes_for_them() {
    let world = World::start(Daemon::scripted().state(one_desktop(vec![turn("t-new", 5)])));

    assert!(world.screen().find(Target::key("sidebar.queue")).is_none());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn collapsing_the_queue_sidebar_moves_the_waiting_pill_and_the_desktops_into_the_title_bar() {
    let mut world = World::start(Daemon::scripted().state(queue(one_desktop(vec![
        turn("a", 50),
        turn("b", 40),
        turn("c", 30),
        turn("d", 20),
    ]))));

    world.gesture(|app| app.click(Target::role("button").name("Collapse sidebar")));
    assert!(world.screen().find(Target::key("sidebar")).is_none());
    assert_eq!(name(&world, "queue-bar.pill"), "4 waiting · a › b › c +1");
    assert_eq!(
        name(&world, "queue-bar.desktop.1"),
        format!(
            "Desktop 1 ({}), 4 turns waiting",
            keys_of(Action::DesktopSelect1)
        )
    );

    world.gesture(|app| app.click(Target::role("button").name("Show sidebar")));
    assert!(world.screen().find(Target::key("queue-bar")).is_none());
    assert!(world.screen().find(Target::key("sidebar.queue")).is_some());

    let mut world =
        World::start(Daemon::scripted().state(queue(one_desktop(vec![session("w1", "working")]))));
    world.gesture(|app| app.click(Target::role("button").name("Collapse sidebar")));
    assert_eq!(name(&world, "queue-bar.pill"), "Nothing owed");
}

#[test]
fn hovering_the_waiting_pill_peeks_at_the_agents_and_a_row_opens_its_agent() {
    let mut world = World::start(
        Daemon::scripted().state(queue(one_desktop(vec![turn("a", 50), turn("b", 40)]))),
    );
    world.gesture(|app| app.click(Target::role("button").name("Collapse sidebar")));
    let centre = |world: &World, key: &str| {
        let [x, y, w, h] = world.screen().bounds(Target::key(key)).expect("it shows");
        (x + w / 2.0, y + h / 2.0)
    };
    let peek = |world: &World| world.screen().find(Target::key("queue-bar.peek"));
    assert!(peek(&world).is_none());

    let pill = centre(&world, "queue-bar.pill");
    world.gesture(|app| app.move_to(pill));
    assert!(peek(&world).is_some(), "hovering the pill peeks");
    assert_eq!(
        world
            .screen()
            .find(Target::key("queue-bar.peek.agent:b"))
            .and_then(|n| n.name),
        Some("b".into())
    );

    let [px, py, pw, ph] = world
        .screen()
        .bounds(Target::key("queue-bar.pill"))
        .expect("the pill shows");
    let below_pill = (px + pw / 2.0, py + ph + 3.0);
    world.gesture(|app| app.move_to(below_pill));
    assert!(peek(&world).is_some(), "crossing to the peek keeps it open");
    let row = centre(&world, "queue-bar.peek.agent:b");
    world.gesture(|app| app.move_to(row));
    assert!(
        peek(&world).is_some(),
        "the peek stays open under the pointer"
    );
    world.gesture(|app| app.click(Target::key("queue-bar.peek.agent:b")));
    assert_eq!(shown(&world), ["b"]);
    assert!(peek(&world).is_none(), "picking a row closes the peek");

    world.gesture(|app| app.move_to((1100.0, 700.0)));
    world.gesture(|app| app.key(chord(Action::SidebarAgentList)));
    world.gesture(|app| app.move_to(pill));
    assert!(peek(&world).is_none(), "the open palette silences the peek");
}

#[test]
fn the_waiting_peeks_columns_keep_clear_of_each_other_in_the_smallest_window_at_every_text_size() {
    let member = |id: &str, chief: bool| attn_protocol::CrewMember {
        id: id.into(),
        name: id.into(),
        chief: Some(chief),
        profile_id: "work".into(),
        revision: 1,
        resolved_agent: "claude".into(),
        ..attn_protocol::CrewMember::default()
    };
    for scale in ["1", "1.5"] {
        let mut state = queue(one_desktop(vec![
            turn("a-long-waiting-agent-name", 50),
            turn("b", 40),
        ]));
        state
            .settings
            .get_or_insert_default()
            .insert("uiScale".to_owned(), scale.to_owned());
        state.crew = Some(vec![member("chief", true), member("scout", false)]);
        let mut world = World::start_sized(Daemon::scripted().state(state), (800.0, 600.0));
        world.gesture(|app| app.click(Target::role("button").name("Collapse sidebar")));
        let [x, y, w, h] = world
            .screen()
            .bounds(Target::key("queue-bar.pill"))
            .expect("the pill shows");
        world.gesture(|app| app.move_to((x + w / 2.0, y + h / 2.0)));
        let screen = world.screen();
        let rows = [
            "queue-bar.peek.member:chief",
            "queue-bar.peek.member:scout",
            "queue-bar.peek.agent:a-long-waiting-agent-name",
        ];
        assert_eq!(
            screen
                .find(Target::key("queue-bar.peek.member:chief.status"))
                .and_then(|n| n.name)
                .as_deref(),
            Some("not set up"),
            "{scale}"
        );
        let shown = |row: &str, part: &str| {
            let [kx, ky, kw, kh] = world
                .runtime()
                .presented(&format!("{row}.keys"))
                .unwrap_or_else(|| panic!("{scale}: {row} has keys"))
                .0;
            let [x, y, w, h] = screen
                .bounds(Target::key(format!("{row}.{part}")))
                .unwrap_or_else(|| panic!("{scale}: {row} has its {part} key"));
            if y >= ky && y + h <= ky + kh {
                assert!(
                    x >= kx - 0.5 && x + w <= kx + kw + 0.5,
                    "{scale}: {row}'s {part} key at {x}..{} is cut by its keys' edges {kx}..{}",
                    x + w,
                    kx + kw
                );
                true
            } else {
                assert!(
                    y >= ky + kh,
                    "{scale}: {row}'s {part} key is cut, neither whole nor gone"
                );
                false
            }
        };
        let head = "queue-bar.peek.agent:a-long-waiting-agent-name";
        let slot_shown = shown(head, "slot");
        let tag_shown = shown(head, "tag");
        assert!(
            slot_shown || !tag_shown,
            "{scale}: the head's second key leaves before its first"
        );
        assert!(
            slot_shown || !crate::wire::mac(),
            "{scale}: with the macOS keymap the head of the queue shows its desktop's key"
        );
        let [panel_x, _, panel_w, _] = screen
            .bounds(Target::key("queue-bar.peek.panel"))
            .expect("the peek shows");
        let mut state_ends = Vec::new();
        for row in rows {
            for part in ["status", "age"] {
                let [px, _, pw, _] = screen
                    .bounds(Target::key(format!("{row}.{part}")))
                    .unwrap_or_else(|| panic!("{scale}: {row} shows its {part}"));
                assert!(
                    px >= panel_x && px + pw <= panel_x + panel_w,
                    "{scale}: {row}'s {part} at {px}..{} is cut by the peek's edge at {}",
                    px + pw,
                    panel_x + panel_w
                );
                if part == "status" {
                    state_ends.push(px + pw);
                }
            }
        }
        assert!(
            state_ends.windows(2).all(|w| (w[0] - w[1]).abs() < 0.5),
            "{scale}: the state badges end at one edge: {state_ends:?}"
        );
        for row in rows {
            let mut parts: Vec<(&str, [f32; 4])> = ["slot", "tag", "status", "age"]
                .into_iter()
                .filter(|part| match (*part, row == head) {
                    ("tag", true) => tag_shown,
                    ("slot", true) => slot_shown,
                    _ => true,
                })
                .filter_map(|part| {
                    screen
                        .bounds(Target::key(format!("{row}.{part}")))
                        .map(|b| (part, b))
                })
                .collect();
            parts.sort_by(|a, b| a.1[0].total_cmp(&b.1[0]));
            for pair in parts.windows(2) {
                let ((before, [bx, _, bw, _]), (after, [ax, ..])) = (pair[0], pair[1]);
                assert!(
                    bx + bw <= ax,
                    "{scale}: {row}'s {before} ends at {} past where its {after} starts at {ax}",
                    bx + bw
                );
            }
        }
    }
}

#[test]
fn collapsing_the_desktop_sidebar_leaves_the_rail_with_home_and_every_desktop_by_its_number() {
    let mut message = one_desktop(vec![turn("t1", 5)]);
    message.desktops.as_mut().unwrap().extend([
        slotted(desktop("d2", "b", "Review", vec![]), 2),
        desktop("d3", "c", "Loose", vec![]),
    ]);
    let mut world = World::start(Daemon::scripted().state(message));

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
    assert!(
        world
            .screen()
            .find(Target::role("main").name("Home"))
            .is_some()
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
fn the_rail_scrolls_to_a_desktop_below_the_window_s_edge_and_selects_it() {
    let mut message = one_desktop(vec![session("s1", "idle")]);
    message.desktops.as_mut().unwrap().extend((2..=30).map(|n| {
        desktop(
            &format!("d{n}"),
            &format!("b{n:03}"),
            &format!("Desk {n}"),
            vec![],
        )
    }));
    let mut world = World::start(Daemon::scripted().state(message));
    world.gesture(|app| app.click(Target::role("button").name("Collapse sidebar")));

    let last = world.screen().get(Target::key("rail.desktop.38"));
    assert_eq!(last.name.as_deref(), Some("Desk 30"));
    world
        .automate(
            "scroll",
            serde_json::json!({"target": {"key": "rail.desktops"}, "dy": 2000}),
        )
        .unwrap();
    world.settle();
    world.gesture(|app| app.click(Target::key("rail.desktop.38")));
    let set = world.daemon.sent_of("desktop_set_current");
    assert_eq!(set.last().unwrap()["desktop_id"], "d30");
}

#[test]
fn in_desktop_flow_the_rail_marks_a_desktop_whose_agent_waits_for_the_user() {
    let mut message = one_desktop(vec![session("asking", "waiting_input")]);
    message.desktops.as_mut().unwrap().push(slotted(
        desktop("d2", "b", "Busy", vec![pane("d2", "p-busy", "busy")]),
        2,
    ));
    message
        .sessions
        .as_mut()
        .unwrap()
        .push(session("busy", "working"));
    let mut world = World::start(Daemon::scripted().state(message));

    world.gesture(|app| app.click(Target::role("button").name("Collapse sidebar")));

    assert!(name(&world, "rail.desktop.1").ends_with(", has turns waiting"));
    assert_eq!(
        name(&world, "rail.desktop.2"),
        format!("Busy ({})", keys_of(Action::DesktopSelect2))
    );
}

#[test]
fn the_rail_names_each_desktop_by_title_and_keys_marks_an_empty_one_and_selects_through_the_daemon()
{
    let mut message = one_desktop(vec![session("s1", "idle")]);
    message.desktops.as_mut().unwrap()[0].name = "Sidebar refinement".into();
    message.desktops.as_mut().unwrap().extend([
        slotted(
            desktop("d2", "b", "Queue work", vec![pane("d2", "p-s2", "s2")]),
            2,
        ),
        slotted(desktop("d3", "c", "Sketches", vec![]), 3),
    ]);
    message
        .sessions
        .as_mut()
        .unwrap()
        .push(session("s2", "waiting_input"));
    let arranged = message.clone();
    let mut world = World::start(Daemon::scripted().state(message));
    world.gesture(|app| app.click(Target::role("button").name("Collapse sidebar")));

    let keys = keys_of;
    let chip = |world: &World, slot: i64| {
        world
            .screen()
            .get(Target::key(format!("rail.desktop.{slot}")))
    };
    for (slot, title, action) in [
        (1, "Sidebar refinement", Action::DesktopSelect1),
        (2, "Queue work", Action::DesktopSelect2),
        (3, "Sketches", Action::DesktopSelect3),
    ] {
        let named = chip(&world, slot).name.unwrap_or_default();
        assert!(
            named.starts_with(&format!("{title} ({})", keys(action))),
            "{named}"
        );
    }
    assert_eq!(chip(&world, 1).value.as_deref(), Some(""));
    assert_eq!(chip(&world, 3).value.as_deref(), Some("Empty desktop"));
    assert!(name(&world, "rail.desktop.2").ends_with(", has turns waiting"));
    assert!(!name(&world, "rail.desktop.1").contains("waiting"));
    assert!(!name(&world, "rail.desktop.3").contains("waiting"));

    world.gesture(|app| app.click(Target::key("rail.desktop.1")));
    assert_eq!(chip(&world, 1).value.as_deref(), Some("current"));
    world.gesture(|app| app.click(Target::key("rail.desktop.2")));
    let set: Vec<_> = world
        .daemon
        .sent_of("desktop_set_current")
        .iter()
        .map(|m| m["desktop_id"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(set.last().map(String::as_str), Some("d2"));
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            current_desktop_id: "d2".into(),
            ..arranged.profiles.unwrap().remove(0)
        },
        desktops: arranged.desktops.unwrap(),
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    assert_eq!(chip(&world, 2).value.as_deref(), Some("current"));
    assert_eq!(chip(&world, 1).value.as_deref(), Some(""));
}

#[test]
fn the_focus_terminal_key_takes_the_keys_from_the_agent_filter_back_to_the_agent_on_screen() {
    let mut message = queue(one_desktop(vec![
        turn("t-old", 120),
        session("w1", "working"),
    ]));
    for desktop in message.desktops.as_mut().unwrap() {
        for pane in &mut desktop.panes {
            pane.runtime_id = format!("rt-{}", pane.session_id);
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
fn the_title_bar_switches_flow_through_the_daemon_setting() {
    let mut world = World::start(Daemon::scripted().state(one_desktop(vec![])));

    world.gesture(|app| app.click(Target::role("button").name("Switch to queue flow")));

    let set = world.daemon.sent_of("set_setting");
    assert_eq!(set.len(), 1);
    assert_eq!(set[0]["key"], "queue_mode_enabled");
    assert_eq!(set[0]["value"], "true");
}

#[test]
fn the_previous_and_next_keys_walk_the_queue_from_the_agent_on_screen_and_wrap() {
    let mut world = World::start(Daemon::scripted().state(queue(one_desktop(vec![
        turn("t-old", 120),
        turn("t-new", 5),
        session("w1", "working"),
        snoozed("s1", 360),
    ]))));
    world.gesture(|app| app.click(Target::key("queue-turn.t-old")));

    world.gesture(|app| app.key(chord(Action::SessionNext)));
    world.gesture(|app| app.key(chord(Action::SessionPrev)));

    assert_eq!(shown(&world), ["t-old", "t-new", "s1"]);
}

#[test]
fn the_desktop_strip_dots_each_chip_where_a_turn_waits_and_the_bar_counts_them() {
    let mut message = queue(one_desktop(vec![turn("t1", 5), turn("t2", 4)]));
    message.sessions.as_mut().unwrap().push(turn("t3", 3));
    message.desktops.as_mut().unwrap().extend([
        slotted(desktop("d2", "b", "Review", vec![]), 2),
        desktop("d3", "c", "Loose", vec![pane("d3", "p9", "t3")]),
    ]);
    let mut world = World::start(Daemon::scripted().state(message));

    assert_eq!(
        world
            .screen()
            .children(Target::key("queue.desktops"))
            .into_iter()
            .filter_map(|n| n.name)
            .collect::<Vec<_>>(),
        [
            format!(
                "Desktop 1 ({}), has turns waiting",
                keys_of(Action::DesktopSelect1)
            ),
            format!("Review ({})", keys_of(Action::DesktopSelect2)),
            "1 more desktop without a shortcut, has turns waiting".to_owned(),
        ]
    );
    world.gesture(|app| app.click(Target::role("button").name("Collapse sidebar")));
    assert_eq!(
        world
            .screen()
            .children(Target::key("queue-bar.desktops"))
            .into_iter()
            .filter(|n| n
                .key
                .as_deref()
                .is_some_and(|k| k.starts_with("queue-bar.desktop")))
            .filter_map(|n| n.name)
            .collect::<Vec<_>>(),
        [
            format!(
                "Desktop 1 ({}), 2 turns waiting",
                keys_of(Action::DesktopSelect1)
            ),
            format!("Review ({})", keys_of(Action::DesktopSelect2)),
            "1 more desktop without a shortcut, 1 turn waiting".to_owned(),
        ]
    );
    world.gesture(|app| app.click(Target::role("button").name("Show sidebar")));

    world.gesture(|app| app.click(Target::key("queue.desktop.2")));
    let set = world.daemon.sent_of("desktop_set_current");
    assert_eq!(set.last().unwrap()["desktop_id"], "d2");
}

#[test]
fn the_desktop_strip_names_the_window_s_desktop_at_home_too_and_its_last_chip_opens_the_overview() {
    let mut message = queue(one_desktop(vec![turn("t1", 5)]));
    message.desktops.as_mut().unwrap()[0].name = "Sidebar refinement".into();
    message
        .desktops
        .as_mut()
        .unwrap()
        .push(slotted(desktop("d2", "b", "Review", vec![]), 2));
    let mut world = World::start(Daemon::scripted().state(message));
    world.gesture(|app| app.key(chord(Action::SessionGoToDashboard)));

    assert_eq!(name(&world, "queue.desktop-current"), "Sidebar refinement");
    let overview = world.screen().get(Target::key("queue.desktop-overview"));
    assert_eq!(overview.name.as_deref(), Some("Desktop overview"));
    assert_eq!(
        overview.description.as_deref(),
        Some(keys_of(Action::DesktopOverview).as_str())
    );

    world.gesture(|app| app.click(Target::key("queue.desktop-overview")));
    assert!(world.screen().find(Target::key("overview")).is_some());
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
            profile_id: "home".into(),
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
    let panes: Vec<_> = sessions
        .iter()
        .enumerate()
        .map(|(i, s)| pane("d1", &format!("p{i}"), &s.id))
        .collect();
    let mut d1 = slotted(desktop("d1", "a", "", panes), 1);
    d1.active_pane_id = format!(
        "p{}",
        sessions.iter().position(|s| s.id == session).unwrap()
    );
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: "work".into(),
            name: "Work".into(),
            current_desktop_id: "d1".into(),
            ..Profile::default()
        },
        desktops: vec![d1],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
}

pub(super) fn tile_close_succeeded(world: &mut World, closed_session: Option<&str>) {
    let closes = world.daemon.sent_of("desktop_close_tile");
    world.daemon.reply_to(
        closes.last().expect("the app sent a tile close"),
        ProfileActionResultMessage {
            action: "desktop_close_tile".into(),
            success: true,
            closed_session_id: closed_session.map(str::to_owned),
            ..ProfileActionResultMessage::new()
        },
    );
    world.settle();
}

pub(super) fn changes(world: &mut World, session: Session) {
    world.daemon.emit(SessionStateChangedMessage {
        session,
        ..SessionStateChangedMessage::new()
    });
    world.settle();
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
    let mut world =
        World::start(Daemon::scripted().state(queue(one_desktop(vec![a.clone(), b.clone()]))));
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
fn a_turn_the_agent_closes_itself_keeps_the_window_where_it_is() {
    let (a, b) = (turn("a", 30), turn("b", 20));
    let mut world =
        World::start(Daemon::scripted().state(queue(one_desktop(vec![a.clone(), b.clone()]))));
    world.gesture(|app| app.click(Target::key("queue-turn.a")));

    changes(
        &mut world,
        Session {
            turn_by_agent: Some(true),
            ..settled("a")
        },
    );

    assert_eq!(shown(&world), ["a"]);
}

#[test]
fn going_home_by_hand_ends_following_the_next_turn() {
    let a = turn("a", 30);
    let mut world = World::start(Daemon::scripted().state(queue(one_desktop(vec![
        a.clone(),
        session("w1", "working"),
    ]))));
    world.gesture(|app| app.click(Target::key("queue-turn.a")));
    changes(&mut world, settled("a"));
    world.gesture(|app| app.click(Target::key("queue.desktop.1")));
    world.gesture(|app| app.click(Target::key("sidebar.home")));

    changes(&mut world, turn("w1", 0));

    assert_eq!(shown(&world), ["a"]);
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

#[test]
fn the_settle_key_goes_home_from_a_settled_agent_when_no_turn_is_owed() {
    let mut world =
        World::start(Daemon::scripted().state(queue(one_desktop(vec![session("w1", "working")]))));
    world.gesture(|app| app.click(Target::key("queue.desktop.1")));

    world.gesture(|app| app.key(chord(Action::SessionSettle)));

    assert_eq!(
        world
            .screen()
            .get(Target::key("sidebar.home"))
            .value
            .as_deref(),
        Some("current")
    );
    assert!(world.daemon.sent_of("settle_turn").is_empty());
}

#[test]
fn the_settle_key_settles_a_finished_agent_on_screen_though_it_owes_no_turn() {
    let finished = Session {
        attention: Some(SessionAttention {
            verdict: "finished".into(),
            decider: "headless/claude-haiku".into(),
            reason: "Nothing is left for anyone".into(),
            label: Some("finished".into()),
            at: "2026-11-27T21:00:00Z".into(),
            ..Default::default()
        }),
        ..session("f", "idle")
    };
    let mut world = World::start(Daemon::scripted().state(queue(one_desktop(vec![finished]))));
    world.gesture(|app| app.click(Target::key("queue.desktop.1")));

    world.gesture(|app| app.key(chord(Action::SessionSettle)));

    assert_eq!(sent_ids(&world, "settle_turn"), ["f"]);
}

#[test]
fn a_closed_turn_in_the_middle_of_the_queue_moves_on_to_a_priority_head() {
    let (a, b, c) = (turn("a", 30), turn("b", 20), turn("c", 10));
    let mut world = World::start(Daemon::scripted().state(queue(one_desktop(vec![
        a.clone(),
        b.clone(),
        c.clone(),
    ]))));
    world.gesture(|app| app.click(Target::key("queue-turn.a")));
    daemon_shows(&mut world, &[&a, &b, &c], "b");
    changes(
        &mut world,
        Session {
            priority: Some(true),
            ..c
        },
    );

    changes(&mut world, settled("b"));

    assert_eq!(shown(&world), ["a", "c"]);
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
fn wait_from_the_snooze_menu_makes_the_agent_wait_until_the_choice() {
    let mut world = World::start(Daemon::scripted().state(the_queue()));

    world.gesture(|app| app.click(Target::role("button").name("Snooze t-new")));
    world.gesture(|app| app.click(Target::role("menu-item").name("Wait until…")));
    assert!(
        world
            .screen()
            .find(Target::role("menu").name("Wait t-new until"))
            .is_some()
    );
    world.gesture(|app| app.click(Target::role("menu-item").name("For 30 minutes")));

    assert_eq!(
        untils(&world, "wait_session"),
        [("t-new".to_owned(), "2026-11-12T09:30:00.000Z".to_owned())]
    );
    assert!(untils(&world, "snooze_turn").is_empty());
}

#[test]
fn escape_closes_the_snooze_menu_and_snoozes_nothing() {
    let mut world = World::start(Daemon::scripted().state(the_queue()));

    world.gesture(|app| app.click(Target::role("button").name("Snooze t-old")));
    world.gesture(|app| app.key(plain(rune::Key::Escape)));

    assert!(world.screen().find(Target::role("menu")).is_none());
    assert!(untils(&world, "snooze_turn").is_empty());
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

#[test]
fn the_snooze_key_opens_the_menu_for_the_agent_on_screen_and_the_arrows_choose() {
    let mut world = World::start(Daemon::scripted().state(queue(one_desktop(vec![
        turn("t-old", 120),
        turn("t-new", 5),
    ]))));
    world.gesture(|app| app.click(Target::key("queue-turn.t-old")));

    world.gesture(|app| app.key(chord(Action::SessionSnooze)));
    assert!(
        world
            .screen()
            .find(Target::role("menu").name("Snooze chief"))
            .is_none()
    );
    assert!(
        world
            .screen()
            .find(Target::role("menu").name("Snooze t-old"))
            .is_some()
    );
    world.gesture(|app| app.key(plain(rune::Key::Down)));
    world.gesture(|app| app.key(plain(rune::Key::Enter)));

    assert_eq!(
        untils(&world, "snooze_turn"),
        [("t-old".to_owned(), "2026-11-12T10:00:00.000Z".to_owned())]
    );
}

#[test]
fn the_snooze_menu_reads_the_time_it_opens_at_after_a_quiet_daemon() {
    let mut world =
        World::start(Daemon::scripted().state(queue(one_desktop(vec![session("w1", "working")]))));
    world.gesture(|app| app.click(Target::key("queue.desktop.1")));
    world.advance(Duration::from_secs(2 * 3600));

    world.gesture(|app| app.key(chord(Action::SessionSnooze)));
    world.gesture(|app| app.key(plain(rune::Key::Down)));
    world.gesture(|app| app.key(plain(rune::Key::Enter)));

    assert_eq!(
        untils(&world, "snooze_turn"),
        [("w1".to_owned(), "2026-11-12T12:00:00.000Z".to_owned())]
    );
}

#[test]
fn the_snooze_menu_closes_when_its_agent_goes_away() {
    let mut world = World::start(Daemon::scripted().state(the_queue()));
    world.gesture(|app| app.click(Target::role("button").name("Snooze t-old")));

    world.daemon.emit(SessionUnregisteredMessage {
        session: turn("t-old", 120),
        ..SessionUnregisteredMessage::new()
    });
    world.settle();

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
fn an_agent_whose_tile_is_off_screen_shows_its_countdown_on_its_row_until_it_settles() {
    let mut world = World::start(Daemon::scripted().state(one_desktop(vec![
        settling("a", 1),
        Session {
            auto_settle_held: Some(true),
            ..turn("b", 5)
        },
    ])));

    assert_eq!(name(&world, "sidebar.session.a.settling"), "Settling");
    assert_eq!(
        name(&world, "sidebar.session.b.settling"),
        "Settling paused"
    );

    world.advance(Duration::from_secs(61));
    assert!(
        world.runtime_is_at_rest(),
        "the drain stops at the deadline"
    );

    world.open_desktop();
    assert!(
        world
            .screen()
            .find(Target::key("sidebar.session.a.settling"))
            .is_none(),
        "the tile shows it"
    );
}

#[test]
fn the_cancel_countdown_key_stops_the_countdowns_on_screen_or_keeps_the_next_turn_of_the_agent_shown()
 {
    let mut world =
        World::start(Daemon::scripted().state(one_desktop(vec![settling("a", 1), turn("b", 5)])));
    world.gesture(|app| app.key(chord(Action::SessionCancelCountdown)));
    assert!(
        sent_ids(&world, "cancel_countdown").is_empty(),
        "nothing is on screen at home"
    );

    changes(&mut world, turn("a", 5));
    world.open_desktop();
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

#[test]
fn the_cancel_countdown_key_leaves_a_countdown_off_screen_and_keeps_the_next_turn_of_the_agent_shown()
 {
    use attn_testkit::tree;
    let mut two = desktop(
        "d1",
        "a",
        "",
        vec![pane("d1", "p0", "a"), pane("d1", "p1", "b")],
    );
    two.tree_json = tree::row([tree::pane("p0"), tree::pane("p1")]).to_string();
    two.active_pane_id = "p0".into();
    let sessions = vec![turn("a", 5), turn("b", 5)];
    let mut world = World::start(Daemon::scripted().state(state(sessions, vec![slotted(two, 1)])));
    world.open_desktop();
    world.gesture(|app| app.key(chord(Action::TerminalToggleMaximize)));
    changes(&mut world, settling("b", 1));

    world.gesture(|app| app.key(chord(Action::SessionCancelCountdown)));
    assert_eq!(
        sent_ids(&world, "cancel_countdown"),
        ["a"],
        "b counts down off screen, so a, shown alone, keeps its next turn"
    );
}

#[test]
fn a_countdown_that_leaves_the_screen_drains_only_the_time_it_has_left() {
    let mut world = World::start(Daemon::scripted().state(one_desktop(vec![turn("a", 5)])));
    world.open_desktop();
    changes(&mut world, settling("a", 1));
    world.advance(Duration::from_secs(50));

    world.gesture(|app| app.click(Target::key("sidebar.home")));
    assert_eq!(name(&world, "sidebar.session.a.settling"), "Settling");
    assert!(
        !world.runtime_is_at_rest(),
        "the bar drains once its agent leaves the screen"
    );
    world.advance(Duration::from_secs(11));

    assert!(
        world.runtime_is_at_rest(),
        "the bar empties at the deadline"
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
fn closing_the_agent_on_screen_in_queue_flow_opens_the_next_turn() {
    let mut world = World::start(
        Daemon::scripted().state(queue(one_desktop(vec![turn("a", 30), turn("b", 20)]))),
    );
    world.gesture(|app| app.click(Target::key("queue-turn.a")));
    daemon_shows(&mut world, &[&turn("a", 30), &turn("b", 20)], "a");

    actions_for(&mut world, "queue-turn.a");
    world.gesture(|app| app.click(Target::key("session.menu.close")));

    assert_eq!(shown(&world), ["a", "b"]);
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
        pane.runtime_id = format!("r-{}", pane.session_id);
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

#[test]
fn rename_session_sends_the_typed_name_and_refuses_an_empty_one() {
    let daemon = Daemon::scripted().state(the_queue());
    daemon.on("rename_session", |r| {
        attn_testkit::message(attn_protocol::RenameResultMessage {
            cmd: "rename_session".into(),
            id: r["session_id"].as_str().unwrap().into(),
            success: true,
            ..attn_protocol::RenameResultMessage::new()
        })
    });
    let mut world = World::start(daemon);
    actions_for(&mut world, "queue-turn.t-old");
    world.gesture(|app| app.click(Target::key("session.menu.rename")));

    world.gesture(|app| app.type_text("   "));
    world.gesture(|app| app.key(plain(rune::Key::Enter)));
    assert!(
        world
            .screen()
            .find(Target::key("session.rename.refused"))
            .is_some()
    );
    assert!(world.daemon.sent_of("rename_session").is_empty());

    world.gesture(|app| app.key(plain(rune::Key::Escape)));
    actions_for(&mut world, "queue-turn.t-old");
    world.gesture(|app| app.click(Target::key("session.menu.rename")));
    world.gesture(|app| app.type_text("docs pass"));
    world.gesture(|app| app.key(plain(rune::Key::Enter)));

    let renamed = world.daemon.sent_of("rename_session");
    assert_eq!(
        (
            renamed[0]["session_id"].as_str(),
            renamed[0]["label"].as_str()
        ),
        (Some("t-old"), Some("docs pass"))
    );
    assert!(world.screen().find(Target::role("dialog")).is_none());
}

#[test]
fn rename_sessions_cancel_closes_sending_nothing_and_save_sends_the_typed_name() {
    let daemon = Daemon::scripted().state(the_queue());
    daemon.on("rename_session", |r| {
        attn_testkit::message(attn_protocol::RenameResultMessage {
            cmd: "rename_session".into(),
            id: r["session_id"].as_str().unwrap().into(),
            success: true,
            ..attn_protocol::RenameResultMessage::new()
        })
    });
    let mut world = World::start(daemon);
    actions_for(&mut world, "queue-turn.t-old");
    world.gesture(|app| app.click(Target::key("session.menu.rename")));
    world.gesture(|app| app.type_text("docs pass"));
    world.gesture(|app| app.click(Target::role("button").name("Cancel")));
    assert!(world.screen().find(Target::role("dialog")).is_none());
    assert!(world.daemon.sent_of("rename_session").is_empty());

    actions_for(&mut world, "queue-turn.t-old");
    world.gesture(|app| app.click(Target::key("session.menu.rename")));
    world.gesture(|app| app.type_text("docs pass"));
    world.gesture(|app| app.click(Target::role("button").name("Save")));

    let renamed = world.daemon.sent_of("rename_session");
    assert_eq!(
        (
            renamed[0]["session_id"].as_str(),
            renamed[0]["label"].as_str()
        ),
        (Some("t-old"), Some("docs pass"))
    );
    assert!(world.screen().find(Target::role("dialog")).is_none());
}

#[test]
fn the_actions_menu_closes_when_its_agent_goes_away() {
    let mut world = World::start(Daemon::scripted().state(the_queue()));
    actions_for(&mut world, "queue-turn.t-old");

    world.daemon.emit(SessionUnregisteredMessage {
        session: turn("t-old", 120),
        ..SessionUnregisteredMessage::new()
    });
    world.settle();

    assert!(world.screen().find(Target::role("menu")).is_none());
}

#[test]
fn an_agents_header_shows_its_turn_settling_and_pressing_it_keeps_the_turn_or_undoes_keeping() {
    let mut world = World::start(Daemon::scripted().state(one_desktop(vec![turn("a", 5)])));
    world.open_desktop();
    assert!(
        world
            .screen()
            .find(Target::key("tile.p0.settling"))
            .is_none()
    );

    changes(&mut world, settling("a", 1));
    assert_eq!(name(&world, "tile.p0.settling"), "Keep this turn");
    assert!(
        !world.runtime_is_at_rest(),
        "the track drains to the deadline"
    );
    world.gesture(|app| app.click(Target::key("tile.p0.settling")));
    assert_eq!(sent_ids(&world, "cancel_countdown"), ["a"]);

    changes(
        &mut world,
        Session {
            auto_settle_held: Some(true),
            ..turn("a", 5)
        },
    );
    assert_eq!(name(&world, "tile.p0.settling"), "Keep this turn");
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest(), "a held countdown stands still");

    changes(
        &mut world,
        Session {
            auto_settle_dismiss_armed: Some(true),
            ..turn("a", 5)
        },
    );
    assert_eq!(
        name(&world, "tile.p0.settling"),
        "Turn kept; undo to let it auto-settle again"
    );
    world.gesture(|app| app.click(Target::key("tile.p0.settling")));
    assert_eq!(sent_ids(&world, "cancel_countdown"), ["a", "a"]);

    changes(&mut world, turn("a", 5));
    assert!(
        world
            .screen()
            .find(Target::key("tile.p0.settling"))
            .is_none()
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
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

    let down: Vec<String> = (0..5).map(|_| walk(rune::Key::Down)).collect();
    assert_eq!(
        down,
        [
            "queue-turn.t-old",
            "queue-turn.t-new",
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
fn up_from_the_filter_reaches_the_last_row_and_a_letter_on_a_row_types_into_the_filter() {
    let mut world = World::start(Daemon::scripted().state(the_queue()));
    world.gesture(|app| app.key(chord(Action::SidebarAgentList)));

    world.gesture(|app| app.key(plain(rune::Key::Up)));
    assert_eq!(reached(&world).as_deref(), Some("queue-snoozed.s1"));
    world.gesture(|app| app.type_text("w"));

    assert_eq!(reached(&world).as_deref(), Some("queue.filter.field"));
    assert!(lines(&world).contains(&"queue-settled.w1".to_owned()));
    assert!(!lines(&world).contains(&"queue-snoozed.s1".to_owned()));
}

#[test]
fn tab_from_the_filter_reaches_the_rows() {
    let mut world = World::start(Daemon::scripted().state(the_queue()));
    world.gesture(|app| app.key(chord(Action::SidebarAgentList)));

    world.gesture(|app| app.key(plain(rune::Key::Tab)));
    assert_eq!(reached(&world).as_deref(), Some("queue-turn.t-old"));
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
            pane.runtime_id = format!("r-{}", pane.session_id);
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
            pane.runtime_id = format!("r-{}", pane.session_id);
        }
        desktops[0].active_pane_id = active.into();
        message
    };
    let mut world = World::start(Daemon::scripted().state(with_terminals("p0")));
    let answer = |r: &serde_json::Value, refused: bool| {
        serde_json::json!({
            "event": "profile_action_result",
            "request_id": r["request_id"],
            "action": "desktop_show_session",
            "success": !refused,
            "error": if refused { "the daemon is shutting down" } else { "" },
        })
    };
    world.daemon.on("desktop_show_session", move |r| {
        answer(r, r["session_id"] == "b")
    });
    let notice = |world: &World| {
        world
            .screen()
            .find(Target::key("notice.text"))
            .and_then(|n| n.name)
    };
    let home = |world: &World| world.screen().find(Target::key("home")).is_some();
    assert!(home(&world));

    world.gesture(|app| app.click(Target::key("queue-turn.b")));
    world.settle();
    assert_eq!(
        notice(&world).as_deref(),
        Some("Could not show that agent: the daemon is shutting down")
    );
    assert!(home(&world), "a show refused from home goes back home");

    world.gesture(|app| app.click(Target::key("queue-turn.a")));
    world.settle();
    world.gesture(|app| app.click(Target::key("queue-turn.b")));
    world.settle();
    assert!(!home(&world));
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
    assert!(home(&world));
    world.daemon.answer_in_turn(
        "desktop_show_session",
        [attn_testkit::Answer::Hold, attn_testkit::Answer::Hold],
    );
    world.gesture(|app| app.click(Target::key("queue-turn.b")));
    world.gesture(|app| app.click(Target::key("queue-turn.a")));
    let asked = world.daemon.sent_of("desktop_show_session");
    let (b, a) = (&asked[asked.len() - 2], &asked[asked.len() - 1]);
    world.daemon.reply_to(a, answer(a, false));
    world.daemon.reply_to(b, answer(b, true));
    world.settle();
    assert!(
        !home(&world),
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

#[test]
fn the_snooze_key_opens_its_menu_centred_over_the_tile_of_the_agent_on_screen() {
    let mut world = World::start(Daemon::scripted().state(queue(one_desktop(vec![
        turn("t-old", 120),
        turn("t-new", 5),
    ]))));
    world.gesture(|app| app.click(Target::key("queue-turn.t-old")));
    let [tx, ty, tw, th] = world
        .screen()
        .bounds(Target::key("tile.p0"))
        .expect("its tile shows");

    world.gesture(|app| app.key(chord(Action::SessionSnooze)));

    let [mx, my, mw, mh] = world
        .screen()
        .bounds(Target::role("menu").name("Snooze t-old"))
        .expect("the menu is open");
    assert!(
        (mx + mw / 2.0 - (tx + tw / 2.0)).abs() < 1.0,
        "menu {:?} centres across tile {:?}",
        [mx, my, mw, mh],
        [tx, ty, tw, th]
    );
    assert!(
        (my + mh / 2.0 - (ty + th / 2.0)).abs() < 1.0,
        "menu {:?} centres down tile {:?}",
        [mx, my, mw, mh],
        [tx, ty, tw, th]
    );
}

#[test]
fn a_long_waiting_pill_keeps_to_its_width_and_leaves_the_title_bar_its_profile_pill() {
    let long = |id: &str, age| Session {
        label: format!("{id} keeps the prompt cache warm across every fork of the conversation"),
        ..turn(id, age)
    };
    let mut world = World::start(Daemon::scripted().state(queue(one_desktop(vec![
        long("a", 50),
        long("b", 40),
        long("c", 30),
    ]))));
    world.gesture(|app| app.click(Target::role("button").name("Collapse sidebar")));
    for width in [1280.0, 900.0] {
        world.resize((width, 700.0));
        let screen = world.screen();
        let bounds = |key: &str| screen.bounds(Target::key(key)).expect("it shows");
        let bar = bounds("titlebar");
        let pill = bounds("queue-bar.pill");
        let profile = bounds("titlebar.profile");
        assert!(
            (124.0..=640.0).contains(&pill[2]),
            "the pill keeps between 124 and 640 wide at {width}: {pill:?}"
        );
        assert!(
            profile[0] + profile[2] <= bar[0] + bar[2],
            "the profile pill stays in the title bar at {width}: {profile:?} in {bar:?}"
        );
    }
}

#[test]
fn a_queue_row_says_its_harness_on_hover_with_its_logo_turned_off() {
    let mut message = queue(one_desktop(vec![Session {
        agent: "codex".into(),
        ..turn("t1", 5)
    }]));
    message
        .settings
        .as_mut()
        .unwrap()
        .insert("sidebar_harness_logos_enabled".into(), "false".into());
    let world = World::start(Daemon::scripted().state(message));
    assert_eq!(
        world
            .screen()
            .get(Target::key("queue-turn.t1"))
            .description
            .as_deref(),
        Some("Codex")
    );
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
fn a_hidden_agent_queues_without_a_desktop_slot_and_opens_in_a_tile_when_chosen() {
    let (message, s1, h1) = with_hidden_turn(&[]);
    let mut world = World::start(Daemon::scripted().state(message));
    assert!(
        world
            .screen()
            .find(Target::key("queue-turn.s1.slot"))
            .is_some()
    );
    assert!(world.screen().find(Target::key("queue-turn.h1")).is_some());
    assert!(
        world
            .screen()
            .find(Target::key("queue-turn.h1.slot"))
            .is_none()
    );

    world.gesture(|app| app.click(Target::key("queue-turn.h1")));
    assert_eq!(sent_ids(&world, "desktop_show_session"), ["h1"]);
    daemon_shows(&mut world, &[&s1, &h1], "h1");
    assert!(world.screen().find(Target::key("tile.p1")).is_some());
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
            runtime_id: format!("rt-{}", s.id),
            ..pane("d1", &format!("p{i}"), &s.id)
        })
        .collect();
    let mut d1 = slotted(desktop("d1", "a", "", panes), 1);
    d1.active_pane_id = "p1".into();
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: "work".into(),
            name: "Work".into(),
            current_desktop_id: "d1".into(),
            ..Profile::default()
        },
        desktops: vec![d1],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    world.gesture(|app| app.type_text("y"));
    let sent = world.daemon.sent_of("pty_input");
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["id"], "rt-h1");
}

#[test]
fn hidden_agents_stay_out_of_the_queue_with_the_setting_off() {
    let (message, _, _) = with_hidden_turn(&[("queue_show_hidden_sessions", "false")]);
    let world = World::start(Daemon::scripted().state(message));
    assert!(world.screen().find(Target::key("queue-turn.s1")).is_some());
    assert!(world.screen().find(Target::key("queue-turn.h1")).is_none());
}

pub(super) fn crowding_desktops(count: usize) -> InitialStateMessage {
    let run = Session {
        automations_queue: Some(true),
        automation: Some(AutomationProvenance {
            definition_id: 1,
            definition_name: "Review".into(),
            run_id: "r1".into(),
            trigger_type: "manual".into(),
            ..AutomationProvenance::default()
        }),
        ..turn("r1", 9)
    };
    let long = Session {
        label: "rework the crowded queue bar".into(),
        ..turn("t1", 5)
    };
    let mut message = queue(one_desktop(vec![long, run]));
    message
        .desktops
        .as_mut()
        .unwrap()
        .extend((2..=count).map(|n| {
            let id = format!("d{n}");
            let pane = pane(&id, &format!("p{n}"), &format!("t{n}"));
            slotted(desktop(&id, &format!("{n:02}"), "", vec![pane]), n as i64)
        }));
    message
        .sessions
        .as_mut()
        .unwrap()
        .extend((2..=count).map(|n| turn(&format!("t{n}"), 5)));
    message
}

/// The queue bar's chips by key, left to right.
fn bar_chips(world: &World) -> Vec<String> {
    world
        .screen()
        .children(Target::key("queue-bar.desktops"))
        .into_iter()
        .filter_map(|n| n.key)
        .filter(|k| k.starts_with("queue-bar.desktop"))
        .collect()
}

fn every_bar_chip(count: usize) -> Vec<String> {
    (1..=count)
        .map(|n| format!("queue-bar.desktop.{n}"))
        .collect()
}

fn arranged_on(world: &mut World, message: &InitialStateMessage, current: &str, count: usize) {
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            current_desktop_id: current.into(),
            ..message.profiles.clone().unwrap().remove(0)
        },
        desktops: message.desktops.clone().unwrap()[..count].to_vec(),
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
}

/// Wide enough for every chip of eight desktops, the runs chip and the waiting pill.
const ROOMY: (f32, f32) = (1400.0, 900.0);
/// At Home, too narrow for the chips of eight desktops beside the waiting pill and the runs chip
/// (they need a window 880 wide), and wide enough for the chips of three (730).
const CROWDED_AT_HOME: (f32, f32) = (800.0, 900.0);
/// On desktop 1 of a Mac, too narrow for the chips of eight desktops beside the waiting pill, the
/// runs chip and its two tiles' shelf (they need a window ~1066 wide), and wide enough for them
/// beside desktop 3's single tile (~926) without shrinking the runs chip.
const CROWDED_BESIDE_SHELF: (f32, f32) = (940.0, 900.0);

/// [`CROWDED_BESIDE_SHELF`], less the room macOS's traffic lights take that this platform's title
/// bar does not, so the queue bar has a Mac's room on either platform.
fn crowded_beside_shelf(world: &World) -> (f32, f32) {
    let (width, height) = CROWDED_BESIDE_SHELF;
    let lights = world.runtime().chrome_insets().leading;
    (width - (MACOS_WINDOW_CONTROLS - lights), height)
}

/// The queue bar crowded by eight desktops, on desktop 1 where its tiles leave the shelf
/// beside the chips, or at Home.
fn crowded_bar(on_desktop: bool) -> (World, InitialStateMessage) {
    let message = crowding_desktops(8);
    let mut world = World::start(Daemon::scripted().state(message.clone()));
    if on_desktop {
        world.gesture(|app| app.click(Target::key("queue.desktop.1")));
    }
    world.gesture(|app| app.click(Target::role("button").name("Collapse sidebar")));
    world.resize(ROOMY);
    assert_eq!(bar_chips(&world), every_bar_chip(8));
    assert!(
        pill_shows_crumbs(&world),
        "a roomy bar shows the pill's crumbs"
    );
    world.resize(if on_desktop {
        crowded_beside_shelf(&world)
    } else {
        CROWDED_AT_HOME
    });
    (world, message)
}

#[test]
fn no_part_of_the_title_bar_covers_another_in_a_narrow_or_wide_window_at_every_text_size() {
    for (scale, collapsed) in ["1", "1.25", "1.5"]
        .into_iter()
        .flat_map(|scale| [(scale, true), (scale, false)])
    {
        let mut message = crowding_desktops(8);
        message
            .settings
            .get_or_insert_default()
            .insert("uiScale".to_owned(), scale.to_owned());
        message.profiles.as_mut().unwrap()[0].name = "Work-build-and-release-platform".into();
        for desktop in message.desktops.as_mut().unwrap() {
            desktop.name = format!("{}-build-and-release-platform-migration", desktop.name);
        }
        let critical = attn_protocol::Notification {
            id: "n1".into(),
            kind: "task_failed".into(),
            severity: "critical".into(),
            title: "The nightly review automation failed three times in a row and stopped retrying"
                .into(),
            created_at: ago(5),
            ..attn_protocol::Notification::default()
        };
        let daemon = Daemon::scripted().state(message);
        daemon.on("notification_list", move |r| {
            attn_testkit::message(attn_protocol::NotificationListResultMessage {
                request_id: r["request_id"].as_str().unwrap_or_default().into(),
                success: true,
                notifications: Some(vec![critical.clone()]),
                unread_count: 1,
                unread_critical_count: 1,
                critical_title: Some(critical.title.clone()),
                ..attn_protocol::NotificationListResultMessage::new()
            })
        });
        let mut world = World::start_sized(daemon, (800.0, 600.0));
        world.gesture(|app| app.click(Target::key("queue.desktop.1")));
        if collapsed {
            world.gesture(|app| app.click(Target::role("button").name("Collapse sidebar")));
            world.settle();
            assert!(
                world.screen().find(Target::key("queue-bar.pill")).is_some(),
                "{scale}: the waiting pill shows"
            );
        }
        for width in TITLE_BAR_WIDTHS {
            world.resize((width, 600.0));
            assert_no_title_bar_part_covers_another(
                &world,
                &format!("{scale} collapsed {collapsed} at {width}"),
            );
        }
        if collapsed {
            world.resize((2400.0, 900.0));
            let screen = world.screen();
            for key in ["sidebar.critical", "shelf.slot", "queue-bar.desktop.8"] {
                assert!(
                    screen.find(Target::key(key)).is_some(),
                    "{scale}: a roomy bar shows {key} again"
                );
            }
            let [.., profile, _] = screen.bounds(Target::key("titlebar.profile")).unwrap();
            assert!(
                profile > 100.0,
                "{scale}: the profile pill says its name again: {profile}"
            );
        }
    }
}

/// The smallest window, and one where the waiting pill shows its crumbs cut short beside the
/// desktop chips and the critical notification.
const TITLE_BAR_WIDTHS: [f32; 2] = [800.0, 1200.0];

fn assert_no_title_bar_part_covers_another(world: &World, at: &str) {
    let elements = world.runtime().elements();
    let window = elements
        .iter()
        .find(|e| e.key.as_deref() == Some("titlebar"))
        .map(|e| e.rect[0] + e.rect[2])
        .expect("the title bar shows");
    let pieces: Vec<_> = elements
        .iter()
        .filter(|e| {
            !e.exiting
                && e.opacity > 0.0
                && e.rect[2] > 0.0
                && e.path.contains("titlebar")
                && (e.focusable
                    || e.text.is_some()
                    || e.key.as_deref().is_some_and(|k| k.ends_with(".waiting")))
        })
        .collect();
    for piece in &pieces {
        let [x, _, w, _] = piece.rect;
        assert!(
            x >= 0.0 && x + w <= window + 0.5,
            "{at}: {:?} lies past the window at {x}..{}",
            piece.key,
            x + w
        );
    }
    for (i, a) in pieces.iter().enumerate() {
        for b in &pieces[i + 1..] {
            let among_chips = |e: &&rune::ElementInfo| e.path.contains("queue-bar.desktops/");
            if a.path.starts_with(&b.path)
                || b.path.starts_with(&a.path)
                || (among_chips(a) && among_chips(b))
            {
                continue;
            }
            let ([ax, ay, aw, ah], [bx, by, bw, bh]) = (a.rect, b.rect);
            let apart = ax + aw <= bx + 0.5
                || bx + bw <= ax + 0.5
                || ay + ah <= by + 0.5
                || by + bh <= ay + 0.5;
            assert!(
                apart,
                "{at}: {:?} {:?} at {:?} covers {:?} {:?} at {:?}",
                a.key, a.text, a.rect, b.key, b.text, b.rect
            );
        }
    }
}

#[test]
fn a_crowded_queue_bar_keeps_the_window_s_desktop_and_gathers_the_rest_into_the_extras_chip() {
    let (mut world, message) = crowded_bar(true);
    let has = |world: &World, key: &str| world.screen().find(Target::key(key)).is_some();

    assert_eq!(
        bar_chips(&world),
        ["queue-bar.desktop.1", "queue-bar.desktop-extras"]
    );
    assert!(
        !pill_shows_crumbs(&world),
        "the bar gives up the pill's crumbs before it gathers the desktops"
    );
    assert_eq!(
        name(&world, "queue-bar.desktop-extras"),
        "7 more desktops, 7 turns waiting"
    );
    assert!(
        !has(&world, "queue-bar.runs"),
        "a crowded bar leaves out the runs chip"
    );
    let [x, _, w, _] = world
        .screen()
        .bounds(Target::key("queue-bar.desktop-extras"))
        .unwrap();
    let [toolbar, ..] = world
        .screen()
        .bounds(Target::key("titlebar.right"))
        .unwrap();
    assert!(x + w <= toolbar, "the extras chip stays off the toolbar");
    let [bx, by, bw, _] = world
        .runtime()
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("queue-bar.desktop-extras.waiting"))
        .expect("the extras chip counts its waiting turns")
        .rect;
    assert!(
        bx + bw <= toolbar,
        "the extras chip's count ends at {} over the toolbar at {toolbar}",
        bx + bw
    );
    assert!(
        by >= 0.0,
        "the extras chip's count rises past the bar's top edge to {by}"
    );
    let count = world
        .runtime()
        .elements()
        .into_iter()
        .find(|e| {
            e.text
                .as_deref()
                .is_some_and(|said| said.ends_with(" waiting"))
        })
        .expect("the waiting pill says how many wait");
    let said = count.text.unwrap();
    let whole = attn_ui::system::width_of(said.clone(), attn_ui::system::Type::Control);
    assert!(
        count.rect[2] >= whole - 0.5,
        "the pill cuts its count {said:?} to {} of {whole}",
        count.rect[2]
    );
    let bounds = |key: &str| world.screen().bounds(Target::key(key)).unwrap();
    let [shelf_x, _, shelf_w, _] = bounds("shelf.slot");
    let [current, ..] = bounds("queue-bar.desktop.1");
    assert!(
        shelf_x + shelf_w <= current,
        "the shelf stops before the desktop chips"
    );

    arranged_on(&mut world, &message, "d3", 8);
    assert_eq!(
        bar_chips(&world),
        every_bar_chip(8),
        "desktop 3's single tile leaves its shelf room for every chip"
    );
    world.resize(CROWDED_AT_HOME);
    assert_eq!(
        bar_chips(&world),
        ["queue-bar.desktop.3", "queue-bar.desktop-extras"]
    );

    world.gesture(|app| app.click(Target::key("queue-bar.desktop-extras")));
    assert!(has(&world, "overview"));
    world.gesture(|app| app.key(chord(Action::DesktopOverview)));

    world.resize(ROOMY);
    assert_eq!(bar_chips(&world), every_bar_chip(8));
    assert!(has(&world, "queue-bar.runs"));
}

#[test]
fn a_crowded_queue_bar_shows_every_chip_again_when_its_desktops_change_and_fit_at_the_same_width() {
    let (mut world, message) = crowded_bar(false);
    assert_eq!(
        bar_chips(&world),
        ["queue-bar.desktop.1", "queue-bar.desktop-extras"]
    );

    arranged_on(&mut world, &message, "d1", 3);
    assert_eq!(bar_chips(&world), every_bar_chip(3));
}

/// Whether the waiting pill draws the agents whose turns wait after its count.
fn pill_shows_crumbs(world: &World) -> bool {
    world.runtime().elements().into_iter().any(|e| {
        e.path.contains("/queue-bar.pill/")
            && e.text.as_deref().is_some_and(|said| said.starts_with("· "))
    })
}

/// How many desktop chips the queue bar draws on each frame `recording` sampled.
fn bar_chips_drawn(recording: &rune::motion_gate::Recording) -> Vec<usize> {
    (0..recording.frames)
        .map(|k| {
            recording
                .tracks
                .iter()
                .filter(|t| {
                    t.path.rsplit('/').next().is_some_and(|key| {
                        key.starts_with("queue-bar.desktop.") && !key.ends_with(".waiting")
                    }) && t.frames.iter().any(|(f, snap)| *f == k && snap.op > 0.0)
                })
                .count()
        })
        .collect()
}

#[test]
fn a_queue_bar_crowds_or_shows_every_chip_from_the_first_frame_of_a_resize_or_desktop_switch() {
    let (mut world, message) = crowded_bar(true);
    world.resize(ROOMY);
    let crowded = crowded_beside_shelf(&world);

    let narrowed = world.record(60.0, 0.25, |_, app| {
        app.resize(crowded);
    });
    let drawn = bar_chips_drawn(&narrowed);
    assert_eq!(drawn[0], 8, "the roomy bar showed every chip: {drawn:?}");
    assert!(
        drawn[1..].iter().all(|n| *n == 1),
        "narrowed, the bar draws only the window's desktop's chip from its first frame: {drawn:?}"
    );

    let switch_to = |current: &str| {
        let message = message.clone();
        let current = current.to_owned();
        move |daemon: &Daemon, _: &mut attn_testkit::Driver| {
            daemon.emit(ProfileArrangementChangedMessage {
                profile: Profile {
                    current_desktop_id: current,
                    ..message.profiles.clone().unwrap().remove(0)
                },
                desktops: message.desktops.clone().unwrap(),
                ..ProfileArrangementChangedMessage::new()
            });
        }
    };
    let roomier = world.record(60.0, 0.25, switch_to("d3"));
    let drawn = bar_chips_drawn(&roomier);
    assert!(
        drawn[1..].iter().all(|n| *n == 8),
        "on desktop 3, whose shelf leaves room, the bar measures again and shows every chip from the switch's first frame: {drawn:?}"
    );

    let back = world.record(60.0, 0.25, switch_to("d1"));
    let drawn = bar_chips_drawn(&back);
    assert!(
        drawn[1..].iter().all(|n| *n == 1),
        "back on desktop 1 it crowds from the switch's first frame: {drawn:?}"
    );
    assert_eq!(
        bar_chips(&world),
        ["queue-bar.desktop.1", "queue-bar.desktop-extras"]
    );
}

#[test]
fn the_queue_sidebar_at_150_percent_text_stands_no_taller_than_it_did_before_the_design_system() {
    let mut message = the_queue();
    message
        .settings
        .get_or_insert_default()
        .insert("uiScale".to_owned(), "1.5".to_owned());
    let world = World::start_sized(Daemon::scripted().state(message), (800.0, 600.0));
    let screen = world.screen();
    let mut keys = vec!["sidebar.crew.section".to_owned()];
    keys.extend(lines(&world));
    let lines: Vec<[f32; 4]> = keys
        .iter()
        .map(|key| screen.bounds(Target::key(key)).expect(key))
        .collect();
    let top = lines.iter().map(|b| b[1]).fold(f32::INFINITY, f32::min);
    let bottom = lines.iter().map(|b| b[1] + b[3]).fold(0.0, f32::max);
    let stands = bottom - top;
    assert!(
        stands <= QUEUE_ON_MAIN,
        "the queue's lines stand {stands}, past the {QUEUE_ON_MAIN} they stood before"
    );
}

/// How tall [`the_queue`]'s lines stood at 150% text in the smallest window before the design
/// system: the crew head, the Chief, the waiting head, two turns, the agent list's toggle and
/// its counts, and the gaps between the sections: 219, measured with this test at 9a16295f7.
const QUEUE_ON_MAIN: f32 = 219.0;

#[test]
fn a_delegated_turn_keeps_its_chain_chip_and_its_name_floor_beside_three_hover_controls_at_the_narrowest_sidebar()
 {
    use attn_protocol::SessionDelegationRole;
    let delegated = Session {
        dispatcher_session_id: Some("t-old".into()),
        delegation_role: Some(SessionDelegationRole {
            name: "Builder".into(),
            ..SessionDelegationRole::default()
        }),
        label: "Rework the ledger's sweep across every profile".into(),
        ..turn("t-new", 5)
    };
    let mut message = queue(one_desktop(vec![delegated, turn("t-old", 120)]));
    message
        .settings
        .get_or_insert_default()
        .insert("sidebar_width".to_owned(), "200".to_owned());
    let mut world = World::start(Daemon::scripted().state(message));
    let row = "queue-turn.t-new";
    let [x, y, w, h] = world.rect(row).map(|v| v as f32);
    world.gesture(|app| app.move_to((x + w / 4.0, y + h / 2.0)));
    let screen = world.screen();
    let bounds = |key: &str| screen.bounds(Target::key(key)).expect(key);
    let [chain_x, ..] = bounds(&format!("{row}.chain"));
    for control in ["settle", "snooze", "actions"] {
        let [cx, _, cw, _] = bounds(&format!("{row}.{control}"));
        assert!(
            cx + cw <= chain_x + 0.5,
            "{control} ends at {} over the chain chip at {chain_x}",
            cx + cw
        );
    }
    let [_, _, name_w, _] = screen
        .bounds(Target::role("label").name("Rework the ledger's sweep across every profile"))
        .expect("the name");
    assert!(name_w >= 46.0, "the name keeps {name_w} of its 46 floor");
}

/// The queue bar collapsed beside macOS's traffic lights on desktop 1 of `message`, with an
/// unread critical notification, in a window `size`.
fn crowded_with_a_critical_notification(message: InitialStateMessage, size: (f32, f32)) -> World {
    let daemon = Daemon::scripted().state(message);
    daemon.on("notification_list", |r| {
        attn_testkit::message(attn_protocol::NotificationListResultMessage {
            request_id: r["request_id"].as_str().unwrap_or_default().into(),
            success: true,
            unread_count: 1,
            unread_critical_count: 1,
            critical_title: Some("The nightly review automation failed".into()),
            ..attn_protocol::NotificationListResultMessage::new()
        })
    });
    let mut world = World::start_sized(daemon, (2400.0, 900.0));
    world.gesture(|app| app.click(Target::key("queue.desktop.1")));
    world.gesture(|app| app.click(Target::role("button").name("Collapse sidebar")));
    assert!(
        world
            .screen()
            .find(Target::key("sidebar.critical"))
            .is_some()
    );
    world.resize(size);
    world
}

#[test]
fn closing_the_columns_that_crowded_out_the_critical_notification_brings_it_back_at_the_same_width()
{
    let mut six_columns = crowding_desktops(8);
    six_columns.profiles.as_mut().unwrap()[0].name = "Work-build-and-release-platform".into();
    six_columns.sessions.as_mut().unwrap()[1].automation = None;
    let mut panes = six_columns.desktops.as_ref().unwrap()[0].panes.clone();
    for n in 2..6 {
        let id = format!("extra{n}");
        six_columns
            .sessions
            .as_mut()
            .unwrap()
            .push(session(&id, "working"));
        panes.push(pane("d1", &format!("p{n}"), &id));
    }
    let mut one_column = six_columns.clone();
    one_column.desktops.as_mut().unwrap()[0] =
        slotted(desktop("d1", "a", "", vec![panes[0].clone()]), 1);
    six_columns.desktops.as_mut().unwrap()[0] = slotted(desktop("d1", "a", "", panes), 1);
    let has = |world: &World, key: &str| world.screen().find(Target::key(key)).is_some();
    let mut crowded_out = 0;
    for width in (900..=1300).step_by(20) {
        let size = (width as f32, 900.0);
        if !has(
            &crowded_with_a_critical_notification(one_column.clone(), size),
            "sidebar.critical",
        ) {
            continue;
        }
        let mut world = crowded_with_a_critical_notification(six_columns.clone(), size);
        if has(&world, "sidebar.critical") || !has(&world, "shelf") {
            continue;
        }
        crowded_out += 1;
        arranged_on(&mut world, &one_column, "d1", 8);
        assert!(!has(&world, "shelf"));
        assert!(
            has(&world, "sidebar.critical"),
            "at {width}, with the columns closed the critical notification shows again, as in a window opened so"
        );
    }
    assert_ne!(
        crowded_out, 0,
        "some width lets six columns' shelf crowd out the critical notification that one column leaves room for"
    );
}

#[test]
fn narrowing_the_queue_bar_keeps_the_waiting_pill_whole_and_pressable() {
    let mut message = queue(one_desktop(vec![
        turn("t1", 5),
        session("t2", "working"),
        session("t3", "working"),
        session("t4", "working"),
    ]));
    message.desktops.as_mut().unwrap().extend(
        (2..=8).map(|n| slotted(desktop(&format!("d{n}"), &format!("{n:02}"), "", vec![]), n)),
    );
    let settings = message.settings.get_or_insert_default();
    settings.insert("uiScale".into(), "1.25".into());
    settings.insert("narrowest_tile_cols".into(), "100".into());
    message.profiles.as_mut().unwrap()[0].name = "Work-build-and-release-platform".into();
    let mut world = crowded_with_a_critical_notification(message, (1600.0, 900.0));

    world.resize((800.0, 900.0));
    let count = world
        .runtime()
        .elements()
        .into_iter()
        .find(|e| {
            e.path.contains("/queue-bar.pill/")
                && e.text
                    .as_deref()
                    .is_some_and(|said| said.ends_with(" waiting"))
        })
        .expect("the pill says how many wait");
    let said = count.text.clone().unwrap();
    let [x, _, w, _] = world
        .runtime()
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("queue-bar.pill"))
        .expect("the pill is drawn")
        .visible;
    let [cx, _, cw, _] = count.rect;
    assert!(
        cw > 0.0 && x <= cx + 0.5 && cx + cw <= x + w + 0.5,
        "the narrowed pill, {x}..{} drawn, holds its count {said:?} at {cx}..{}",
        x + w,
        cx + cw
    );
    world.gesture(|app| app.click(Target::key("queue-bar.pill")));
    assert!(
        world.screen().find(Target::key("palette.dialog")).is_some(),
        "the narrowed pill still opens the waiting agents"
    );
}

#[test]
fn a_queue_bar_narrowed_to_the_smallest_window_keeps_off_the_toolbar_from_its_first_frame() {
    for scale in ["1", "1.25", "1.5"] {
        let mut message = crowding_desktops(8);
        message
            .settings
            .get_or_insert_default()
            .insert("uiScale".into(), scale.into());
        message.profiles.as_mut().unwrap()[0].name = "Work-build-and-release-platform".into();
        for desktop in message.desktops.as_mut().unwrap() {
            desktop.name = format!("{}-build-and-release-platform-migration", desktop.name);
        }
        let mut world = crowded_with_a_critical_notification(message, (2400.0, 900.0));
        let recording = world.record(60.0, 0.25, |_, app| {
            app.resize((800.0, 600.0));
        });
        let frames = |key: &str| {
            recording
                .tracks
                .iter()
                .find(|t| t.path.rsplit('/').next() == Some(key))
                .unwrap_or_else(|| panic!("no {key}"))
                .frames
                .clone()
        };
        let middle = frames("titlebar.middle");
        let ends: Vec<_> = recording
            .tracks
            .iter()
            .filter(|t| {
                t.path
                    .rsplit('/')
                    .next()
                    .is_some_and(|k| k.starts_with("titlebar.middle.end."))
            })
            .flat_map(|t| t.frames.iter())
            .collect();
        assert!(!ends.is_empty(), "{scale}: the middle's end is drawn");
        let past: Vec<_> = middle
            .iter()
            .flat_map(|(n, m)| {
                ends.iter()
                    .filter(move |(at, _)| at == n)
                    .map(move |(_, e)| (*n, e.rect[0] - (m.rect[0] + m.rect[2])))
            })
            .filter(|(_, over)| *over > 0.5)
            .collect();
        assert!(
            past.is_empty(),
            "{scale}: the middle's content runs past it toward the toolbar on frames {past:?}"
        );
    }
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
        dispatcher_session_id: Some("auto-root".into()),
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
        dispatcher_session_id: Some("joining-run".into()),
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
        profile_id: "work".into(),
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
                state: "working".into(),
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
fn a_queue_bar_restores_fitting_controls_when_a_desktop_becomes_automation_only() {
    let desktops = |mixed: bool| {
        let mut message = crowding_desktops(8);
        for agent in message.sessions.as_mut().unwrap() {
            if agent.automation.is_none() {
                agent.turn_owed = Some(false);
                agent.turn_opened_at = None;
                agent.state = "working".into();
            }
        }
        let main = vec![pane("d1", "p0", "t1")];
        let mut automation = vec![pane("d-auto", "p-run", "r1")];
        if mixed {
            automation.push(pane("d-auto", "p-manual", "manual"));
            message
                .sessions
                .as_mut()
                .unwrap()
                .push(session("manual", "working"));
        }
        let desktops = message.desktops.as_mut().unwrap();
        desktops[0] = slotted(desktop("d1", "a", "", main), 1);
        desktops.push(desktop("d-auto", "09", "Review", automation));
        message
    };
    let collapsed = |message| {
        let mut world = World::start(Daemon::scripted().state(message));
        world.resize(ROOMY);
        world.gesture(|app| app.click(Target::role("button").name("Collapse sidebar")));
        world
    };
    let mixed = desktops(true);
    let solo = desktops(false);
    let mut transitioning = collapsed(mixed);
    let has_runs = |world: &World| world.screen().find(Target::key("queue-bar.runs")).is_some();
    assert!(has_runs(&transitioning));
    transitioning.resize(CROWDED_AT_HOME);
    assert!(!has_runs(&transitioning));

    let (mut crowded, mut roomy) = (CROWDED_AT_HOME.0 as u32, ROOMY.0 as u32);
    while roomy - crowded > 1 {
        let width = (crowded + roomy) / 2;
        transitioning.resize(ROOMY);
        transitioning.resize((width as f32, ROOMY.1));
        if has_runs(&transitioning) {
            roomy = width;
        } else {
            crowded = width;
        }
    }
    let size = (crowded as f32, ROOMY.1);
    transitioning.resize(ROOMY);
    transitioning.resize(size);
    assert!(!has_runs(&transitioning));
    let mut fresh = collapsed(solo.clone());
    fresh.resize(size);
    assert!(
        has_runs(&fresh),
        "the runs chip fits without the extra desktop"
    );
    assert_eq!(bar_chips(&fresh), every_bar_chip(8));

    let count = solo.desktops.as_ref().unwrap().len();
    transitioning.daemon.emit(SessionUnregisteredMessage {
        session: session("manual", "working"),
        ..SessionUnregisteredMessage::new()
    });
    arranged_on(&mut transitioning, &solo, "d1", count);
    assert!(
        has_runs(&transitioning),
        "at {crowded}px the runs chip fits after the unrelated agent closes"
    );
    assert_eq!(bar_chips(&transitioning), bar_chips(&fresh));
    assert!(transitioning.runtime_is_at_rest());
}
