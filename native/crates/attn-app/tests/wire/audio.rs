use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use attn_app::Action;
use attn_app::audio::{BuiltInPack, Channel, PlayRequest, SoundSource};
use attn_protocol::{
    Ask, AsksUpdatedMessage, Desktop, InitialStateMessage, LaunchStep,
    NotificationListResultMessage, NotificationsUpdatedMessage, OutpostInfo, Profile,
    ProfileActionResultMessage, ProfileArrangementChangedMessage, ProfileID, Session,
    SessionAttention, SessionLaunch, SessionStateChangedMessage, SessionUnregisteredMessage,
    SessionsUpdatedMessage, SettingsUpdatedMessage,
};
use attn_testkit::{Daemon, Target, World, message};
use rune::{Key, KeyEvent, Mods};
use serde_json::json;

use super::sidebar::{chord, desktop, pane, session};

fn settings_map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    let mut map: BTreeMap<String, String> = [
        ("desktop_audio_volume".to_owned(), "0.7".to_owned()),
        ("desktop_audio_pack".to_owned(), "subtle".to_owned()),
        ("asks_enabled".to_owned(), "true".to_owned()),
        ("asks_button_motion".to_owned(), "off".to_owned()),
        ("queue_mode_enabled".to_owned(), "true".to_owned()),
    ]
    .into();
    for (k, v) in pairs {
        map.insert((*k).to_owned(), (*v).to_owned());
    }
    map
}

fn work_profile(current: &str) -> Profile {
    Profile {
        id: ProfileID::new("work"),
        name: "Work".into(),
        current_desktop_id: current.into(),
        ..Profile::default()
    }
}

fn side_profile(current: &str) -> Profile {
    Profile {
        id: ProfileID::new("side"),
        name: "Side".into(),
        current_desktop_id: current.into(),
        ..Profile::default()
    }
}

fn open_ask(id: &str, session_id: &str) -> Ask {
    Ask {
        id: id.into(),
        session_id: attn_protocol::SessionID::new(session_id),
        subject: format!("Question {id}"),
        created_at: "2026-11-12T09:00:00Z".into(),
        ..Ask::default()
    }
}

fn initial_state(
    sessions: Vec<Session>,
    asks: Vec<Ask>,
    settings: &[(&str, &str)],
    outposts: Vec<OutpostInfo>,
) -> InitialStateMessage {
    let panes: Vec<_> = sessions
        .iter()
        .filter(|s| s.profile_id.as_str() == "work")
        .enumerate()
        .map(|(i, s)| pane("d1", &format!("p{}", i + 1), s.id.as_str()))
        .collect();
    InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![work_profile("d1"), side_profile("d2")]),
        desktops: Some(vec![desktop("d1", "a", "Work", panes)]),
        sessions: Some(sessions),
        asks: Some(asks),
        settings: Some(settings_map(settings)),
        outposts: Some(outposts),
        ..InitialStateMessage::new()
    }
}

fn start_audio_world(
    sessions: Vec<Session>,
    asks: Vec<Ask>,
    settings: &[(&str, &str)],
    outposts: Vec<OutpostInfo>,
) -> World {
    let daemon = Daemon::scripted().state(initial_state(sessions, asks, settings, outposts));
    World::start(daemon)
}

fn emit_session(world: &mut World, session: Session) {
    world.daemon.emit(SessionStateChangedMessage {
        session,
        ..SessionStateChangedMessage::new()
    });
    world.settle();
}

fn emit_sessions(world: &mut World, sessions: Vec<Session>) {
    world.daemon.emit(SessionsUpdatedMessage {
        sessions: Some(sessions),
        ..SessionsUpdatedMessage::new()
    });
    world.settle();
}

fn emit_asks(world: &mut World, profile_id: &str, asks: Vec<Ask>) {
    world.daemon.emit(AsksUpdatedMessage {
        profile_id: ProfileID::new(profile_id),
        asks,
        ..AsksUpdatedMessage::new()
    });
    world.settle();
}

fn emit_settings(world: &mut World, pairs: &[(&str, &str)]) {
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(settings_map(pairs)),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
}

fn press_key(world: &mut World, key: &str) {
    world
        .automate("press", json!({"target": {"key": key}}))
        .unwrap_or_else(|why| panic!("press {key}: {why}"));
}

fn assert_played_channels(world: &mut World, expected: &[Channel]) {
    let got: Vec<Channel> = world
        .take_played_sounds()
        .into_iter()
        .map(|p| p.channel)
        .collect();
    assert_eq!(got, expected);
}

#[test]
fn off_by_default_and_startup_reconnect_and_profile_switch_never_play_sounds() {
    let mut off_world = start_audio_world(vec![session("s1", "working")], vec![], &[], vec![]);
    off_world.focus_window(false);
    emit_session(&mut off_world, session("s1", "pending_approval"));
    emit_asks(&mut off_world, "work", vec![open_ask("a1", "s1")]);
    assert!(off_world.take_played_sounds().is_empty());
    assert!(off_world.runtime_is_at_rest());

    let mut approval = session("s_app", "pending_approval");
    approval.turn_owed = Some(true);
    let mut err = session("s_err", "unknown");
    err.state_reason = Some("program_error".into());
    let mut owed = session("s_owed", "waiting_input");
    owed.turn_owed = Some(true);
    let mut delegate = session("s_del", "idle");
    delegate.dispatcher_session_id = Some(attn_protocol::SessionID::new("s_owed"));
    delegate.seed_id = Some("s-del".into());
    let mut side_session = session("s_side", "pending_approval");
    side_session.profile_id = ProfileID::new("side");

    let daemon = Daemon::scripted().state(initial_state(
        vec![
            approval.clone(),
            err.clone(),
            owed.clone(),
            delegate.clone(),
            side_session.clone(),
        ],
        vec![open_ask("a_init", "s_owed")],
        &[
            ("desktop_audio_enabled", "true"),
            (
                "desktop_audio_channels",
                r#"{"delegate_done":{"when":"always"}}"#,
            ),
        ],
        vec![],
    ));
    daemon.on("notification_list", |req| {
        message(NotificationListResultMessage {
            request_id: req["request_id"].as_str().unwrap_or_default().into(),
            success: true,
            unread_count: 2,
            unread_critical_count: 2,
            critical_title: Some("Existing failure".into()),
            notifications: Some(vec![]),
            ..NotificationListResultMessage::new()
        })
    });
    let mut world = World::start(daemon);
    world.focus_window(false);
    assert!(
        world.take_played_sounds().is_empty(),
        "startup with active states and existing unread critical notifications plays nothing"
    );

    world.reconnect();
    assert!(
        world.take_played_sounds().is_empty(),
        "reconnect re-seeds baseline and plays nothing"
    );

    emit_settings(&mut world, &[("desktop_audio_enabled", "false")]);
    emit_settings(
        &mut world,
        &[
            ("desktop_audio_enabled", "true"),
            (
                "desktop_audio_channels",
                r#"{"delegate_done":{"when":"always"}}"#,
            ),
        ],
    );
    assert!(
        world.take_played_sounds().is_empty(),
        "re-enabling desktop audio re-seeds existing states silently"
    );

    let mut other_profile_session = session("s_side_2", "pending_approval");
    other_profile_session.profile_id = ProfileID::new("side");
    emit_session(&mut world, other_profile_session);
    assert!(
        world.take_played_sounds().is_empty(),
        "changes in another profile never play"
    );

    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: side_profile("d2"),
        desktops: vec![desktop("d2", "a", "Side", vec![])],
        ..ProfileArrangementChangedMessage::new()
    });
    world.daemon.emit(AsksUpdatedMessage {
        profile_id: ProfileID::new("side"),
        asks: vec![open_ask("a_side_existing", "s_side")],
        ..AsksUpdatedMessage::new()
    });
    world.daemon.emit(NotificationsUpdatedMessage {
        unread_count: 1,
        unread_critical_count: 1,
        critical_title: Some("Side pre-existing".into()),
        ..NotificationsUpdatedMessage::new()
    });
    world.settle();
    assert!(
        world.take_played_sounds().is_empty(),
        "switching profile seeds existing sessions, asks, and notifications silently"
    );

    world.daemon.emit(AsksUpdatedMessage {
        profile_id: ProfileID::new("side"),
        asks: vec![
            open_ask("a_side_existing", "s_side"),
            open_ask("a_side_new", "s_side"),
        ],
        ..AsksUpdatedMessage::new()
    });
    world.settle();
    assert_played_channels(&mut world, &[Channel::Ask]);

    world.advance(Duration::from_millis(250));
    world.daemon.emit(NotificationsUpdatedMessage {
        unread_count: 2,
        unread_critical_count: 2,
        critical_title: Some("Side new critical".into()),
        ..NotificationsUpdatedMessage::new()
    });
    world.settle();
    assert_played_channels(&mut world, &[Channel::Error]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn each_semantic_channel_triggers_on_transition_and_respects_exclusions() {
    let offline_outpost = OutpostInfo {
        id: "box-offline".into(),
        name: "Offline Box".into(),
        reach: attn_protocol::OutpostReach::Unreachable,
        state: attn_protocol::OutpostState::Lost,
        ..OutpostInfo::default()
    };
    let mut s_offline = session("s_offline", "working");
    s_offline.host = Some("box-offline".into());
    let mut s_snoozed = session("s_snoozed", "working");
    s_snoozed.turn_snoozed_until = Some("2026-11-12T09:00:10Z".into());
    let mut s_auto = session("s_auto", "working");
    s_auto.automations_queue = Some(true);
    let mut s_del = session("s_del", "working");
    s_del.dispatcher_session_id = Some(attn_protocol::SessionID::new("s1"));
    s_del.seed_id = Some("s-del".into());
    let mut s_del_fin = session("s_del_fin", "working");
    s_del_fin.dispatcher_session_id = Some(attn_protocol::SessionID::new("s1"));
    s_del_fin.seed_id = Some("s-delfin".into());
    let mut s_adopted = session("s_adopted", "working");
    s_adopted.dispatcher_session_id = Some(attn_protocol::SessionID::new("s1"));

    let mut world = start_audio_world(
        vec![
            session("s1", "working"),
            session("s2", "working"),
            session("s3", "working"),
            session("s4", "launching"),
            session("s5", "working"),
            s_offline.clone(),
            s_snoozed.clone(),
            s_auto.clone(),
            s_del.clone(),
            s_del_fin.clone(),
            s_adopted.clone(),
        ],
        vec![],
        &[
            ("desktop_audio_enabled", "true"),
            (
                "desktop_audio_channels",
                r#"{"delegate_done":{"when":"always"}}"#,
            ),
        ],
        vec![offline_outpost],
    );
    world.focus_window(false);
    assert!(world.take_played_sounds().is_empty());

    let mut off_app = s_offline.clone();
    off_app.state = attn_protocol::SessionState::PendingApproval;
    emit_session(&mut world, off_app);
    let mut snoozed_app = s_snoozed.clone();
    snoozed_app.state = attn_protocol::SessionState::PendingApproval;
    emit_session(&mut world, snoozed_app);
    assert!(world.take_played_sounds().is_empty());

    let mut s1_app = session("s1", "pending_approval");
    s1_app.turn_owed = Some(true);
    emit_session(&mut world, s1_app.clone());
    assert_eq!(
        world.take_played_sounds(),
        [PlayRequest {
            channel: Channel::Approval,
            sound: SoundSource::BuiltIn {
                pack: BuiltInPack::Subtle,
                channel: Channel::Approval,
            },
            fallback: (BuiltInPack::Subtle, Channel::Approval),
            volume: 0.7,
        }]
    );
    world.advance(Duration::from_millis(300));
    emit_session(&mut world, s1_app);
    assert!(world.take_played_sounds().is_empty());

    let mut s2_prog = session("s2", "waiting_input");
    s2_prog.state_reason = Some("program_error".into());
    s2_prog.turn_owed = Some(true);
    emit_session(&mut world, s2_prog);
    assert_played_channels(&mut world, &[Channel::Error]);

    world.advance(Duration::from_millis(250));
    let mut s3_stop = session("s3", "waiting_input");
    s3_stop.state_reason = Some("stop_failed".into());
    s3_stop.turn_owed = Some(true);
    emit_session(&mut world, s3_stop);
    assert_played_channels(&mut world, &[Channel::Error]);

    world.advance(Duration::from_millis(250));
    emit_session(&mut world, session("s5", "unknown"));
    assert_played_channels(&mut world, &[Channel::Error]);

    world.advance(Duration::from_millis(250));
    let mut s4_launch = session("s4", "launching");
    s4_launch.launch = Some(SessionLaunch {
        steps: vec![LaunchStep {
            kind: attn_protocol::LaunchStepKind::Terminal,
            label: "Start Claude".into(),
            state: attn_protocol::LaunchStepState::Failed,
            error: Some("spawn failed".into()),
            ..LaunchStep::default()
        }],
        ..SessionLaunch::default()
    });
    emit_session(&mut world, s4_launch);
    assert_played_channels(&mut world, &[Channel::Error]);

    world.advance(Duration::from_millis(250));
    world.daemon.emit(NotificationsUpdatedMessage {
        unread_count: 1,
        unread_critical_count: 1,
        critical_title: Some("Task failed".into()),
        ..NotificationsUpdatedMessage::new()
    });
    world.settle();
    assert_played_channels(&mut world, &[Channel::Error]);

    world.advance(Duration::from_millis(250));
    world.daemon.emit(NotificationsUpdatedMessage {
        unread_count: 0,
        unread_critical_count: 0,
        ..NotificationsUpdatedMessage::new()
    });
    world.settle();
    assert!(world.take_played_sounds().is_empty());

    emit_asks(&mut world, "work", vec![open_ask("a_snoozed", "s_snoozed")]);
    assert!(world.take_played_sounds().is_empty());
    emit_asks(
        &mut world,
        "work",
        vec![open_ask("a_snoozed", "s_snoozed"), open_ask("a_live", "s1")],
    );
    assert_played_channels(&mut world, &[Channel::Ask]);

    world.advance(Duration::from_millis(250));
    let mut s1_owed = session("s1", "waiting_input");
    s1_owed.turn_owed = Some(true);
    emit_session(&mut world, s1_owed);
    assert_played_channels(&mut world, &[Channel::TurnOwed]);

    world.advance(Duration::from_millis(250));
    emit_settings(
        &mut world,
        &[
            ("desktop_audio_enabled", "true"),
            ("queue_mode_enabled", "false"),
            (
                "desktop_audio_channels",
                r#"{"delegate_done":{"when":"always"}}"#,
            ),
        ],
    );
    assert!(world.take_played_sounds().is_empty());
    emit_session(&mut world, session("s6", "working"));
    emit_session(&mut world, session("s6", "waiting_input"));
    assert_played_channels(&mut world, &[Channel::TurnOwed]);

    world.advance(Duration::from_millis(250));
    let mut s_del_idle = s_del.clone();
    s_del_idle.state = attn_protocol::SessionState::Idle;
    emit_session(&mut world, s_del_idle);
    assert_played_channels(&mut world, &[Channel::DelegateDone]);

    world.advance(Duration::from_millis(250));
    let mut s_adopted_idle = s_adopted.clone();
    s_adopted_idle.state = attn_protocol::SessionState::Idle;
    emit_session(&mut world, s_adopted_idle);
    assert!(
        world.take_played_sounds().is_empty(),
        "an adopted non-delegated agent finishing quietly must not play delegate_done"
    );

    world.advance(Duration::from_millis(250));
    let mut s_del_marked = s_del_fin.clone();
    s_del_marked.attention = Some(SessionAttention {
        verdict: "finished".into(),
        decider: "rule".into(),
        reason: "done".into(),
        at: "2026-11-12T09:05:00Z".into(),
        ..SessionAttention::default()
    });
    emit_session(&mut world, s_del_marked);
    assert_played_channels(&mut world, &[Channel::DelegateDone]);

    world.advance(Duration::from_millis(250));
    world.daemon.emit(SessionUnregisteredMessage {
        session: s_auto,
        ..SessionUnregisteredMessage::new()
    });
    world.settle();
    assert_played_channels(&mut world, &[Channel::DelegateDone]);

    world.advance(Duration::from_millis(250));
    let mut s_del_err = session("s_del_err", "working");
    s_del_err.dispatcher_session_id = Some(attn_protocol::SessionID::new("s1"));
    s_del_err.seed_id = Some("s-delerr".into());
    emit_session(&mut world, s_del_err.clone());
    s_del_err.state = attn_protocol::SessionState::Unknown;
    s_del_err.state_reason = Some("program_error".into());
    emit_session(&mut world, s_del_err.clone());
    assert_played_channels(&mut world, &[Channel::Error]);
    world.advance(Duration::from_millis(250));
    world.daemon.emit(SessionUnregisteredMessage {
        session: s_del_err,
        ..SessionUnregisteredMessage::new()
    });
    world.settle();
    assert!(world.take_played_sounds().is_empty());

    emit_asks(&mut world, "work", vec![]);
    emit_sessions(&mut world, vec![session("s1", "idle")]);
    world.advance(Duration::from_secs(10));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_bots_worker_plays_no_sound() {
    let settings = settings_map(&[
        ("desktop_audio_enabled", "true"),
        (
            "desktop_audio_channels",
            r#"{"delegate_done":{"when":"always"}}"#,
        ),
        ("modules_enabled", "true"),
        ("chat_agents_enabled", "true"),
        ("bots_enabled", "true"),
    ]);
    let delegate = |id: &str, state: &str, worker_of: Option<&str>| Session {
        dispatcher_session_id: Some(attn_protocol::SessionID::new("s_bot")),
        seed_id: Some("s-seed".into()),
        worker_of: worker_of.map(str::to_owned),
        ..session(id, state)
    };
    let mut world = World::start(Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        sessions: Some(vec![
            session("s1", "working"),
            delegate("s_worker", "working", Some("ledger")),
            delegate("s_agent", "working", None),
        ]),
        settings: Some(settings),
        ..InitialStateMessage::new()
    }));
    world.settle();
    for state in ["pending_approval", "working", "idle"] {
        emit_session(&mut world, delegate("s_worker", state, Some("ledger")));
        assert!(
            world.take_played_sounds().is_empty(),
            "a worker that is {state} plays a sound"
        );
        world.advance(Duration::from_millis(250));
    }
    emit_session(&mut world, delegate("s_agent", "idle", None));
    assert_played_channels(&mut world, &[Channel::DelegateDone]);
}

#[test]
fn focus_gate_skips_unknown_tracks_popped_out_tiles_and_skips_when_locked() {
    let mut popped = attn_testkit::tree::pane("p2");
    popped["window"] = json!({ "x": 120.0, "y": 120.0, "width": 520.0, "height": 360.0 });
    let popped_tree = attn_testkit::tree::row([attn_testkit::tree::pane("p1"), popped]).to_string();
    let d1 = Desktop {
        id: "d1".into(),
        profile_id: ProfileID::new("work"),
        name: "Work".into(),
        order_key: "a".into(),
        active_pane_id: "p1".into(),
        tree_json: popped_tree,
        panes: vec![pane("d1", "p1", "s1"), pane("d1", "p2", "s2")],
        ..Desktop::default()
    };
    let mut s_del = session("s_del", "working");
    s_del.dispatcher_session_id = Some(attn_protocol::SessionID::new("s1"));
    s_del.seed_id = Some("s-del".into());
    let daemon = Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![work_profile("d1")]),
        desktops: Some(vec![d1]),
        sessions: Some(vec![
            session("s1", "working"),
            session("s2", "working"),
            s_del.clone(),
        ]),
        settings: Some(settings_map(&[
            ("desktop_audio_enabled", "true"),
            (
                "desktop_audio_channels",
                r#"{"delegate_done":{"when":"focused"}}"#,
            ),
        ])),
        ..InitialStateMessage::new()
    });
    daemon.on("desktop_bring_back_leaf", |req| {
        message(ProfileActionResultMessage {
            request_id: req["request_id"].as_str().unwrap_or_default().into(),
            action: "desktop_bring_back_leaf".into(),
            success: true,
            ..ProfileActionResultMessage::new()
        })
    });
    let mut world = World::start(daemon);
    let tile_key = world.tile_windows()[0].key.clone();

    emit_asks(&mut world, "work", vec![open_ask("a_unknown", "s1")]);
    let mut del_done = s_del.clone();
    del_done.state = attn_protocol::SessionState::Idle;
    emit_session(&mut world, del_done);
    assert!(
        world.take_played_sounds().is_empty(),
        "both blurred and focused gates skip while AppFocus is Unknown"
    );
    emit_session(&mut world, session("s1", "pending_approval"));
    assert_played_channels(&mut world, &[Channel::Approval]);

    world.advance(Duration::from_millis(250));
    world.focus_window(true);
    emit_asks(
        &mut world,
        "work",
        vec![open_ask("a_unknown", "s1"), open_ask("a_focused", "s1")],
    );
    assert!(world.take_played_sounds().is_empty());
    emit_session(&mut world, s_del.clone());
    let mut del_done_2 = s_del.clone();
    del_done_2.state = attn_protocol::SessionState::Idle;
    emit_session(&mut world, del_done_2);
    assert_played_channels(&mut world, &[Channel::DelegateDone]);

    world.advance(Duration::from_millis(250));
    world.focus_window(false);
    world.focus_tile_window(&tile_key, true);
    emit_asks(
        &mut world,
        "work",
        vec![
            open_ask("a_unknown", "s1"),
            open_ask("a_focused", "s1"),
            open_ask("a_tile_focused", "s1"),
        ],
    );
    assert!(
        world.take_played_sounds().is_empty(),
        "focusing a popped-out tile counts as attn Focused"
    );
    emit_session(&mut world, s_del.clone());
    let mut del_done_3 = s_del.clone();
    del_done_3.state = attn_protocol::SessionState::Idle;
    emit_session(&mut world, del_done_3);
    assert_played_channels(&mut world, &[Channel::DelegateDone]);

    world.advance(Duration::from_millis(250));
    world.focus_tile_window(&tile_key, false);
    emit_session(&mut world, s_del.clone());
    let mut del_done_4 = s_del.clone();
    del_done_4.state = attn_protocol::SessionState::Idle;
    emit_session(&mut world, del_done_4);
    assert!(world.take_played_sounds().is_empty());
    emit_asks(
        &mut world,
        "work",
        vec![
            open_ask("a_unknown", "s1"),
            open_ask("a_focused", "s1"),
            open_ask("a_tile_focused", "s1"),
            open_ask("a_blurred", "s1"),
        ],
    );
    assert_played_channels(&mut world, &[Channel::Ask]);

    world.advance(Duration::from_millis(250));
    world.focus_tile_window(&tile_key, true);
    world.close_tile_window(&tile_key);
    emit_asks(
        &mut world,
        "work",
        vec![
            open_ask("a_unknown", "s1"),
            open_ask("a_focused", "s1"),
            open_ask("a_tile_focused", "s1"),
            open_ask("a_blurred", "s1"),
            open_ask("a_after_close", "s1"),
        ],
    );
    assert_played_channels(&mut world, &[Channel::Ask]);

    world.advance(Duration::from_millis(250));
    world.lock_screen(true);
    emit_session(&mut world, session("s2", "pending_approval"));
    assert!(world.take_played_sounds().is_empty());

    world.lock_screen(false);
    emit_session(&mut world, session("s2", "working"));
    emit_session(&mut world, session("s2", "pending_approval"));
    assert_played_channels(&mut world, &[Channel::Approval]);

    assert!(world.runtime_is_at_rest() && world.tile_windows_are_at_rest());
}

#[test]
fn coalescing_picks_highest_priority_and_enforces_250ms_quiet_window_without_timers() {
    let mut world = start_audio_world(
        vec![
            session("s1", "working"),
            session("s2", "working"),
            session("s3", "working"),
            session("s4", "working"),
        ],
        vec![],
        &[("desktop_audio_enabled", "true")],
        vec![],
    );
    world.focus_window(false);

    let mut s1 = session("s1", "pending_approval");
    s1.turn_owed = Some(true);
    let mut s2 = session("s2", "unknown");
    s2.state_reason = Some("program_error".into());
    let mut s3 = session("s3", "waiting_input");
    s3.turn_owed = Some(true);
    emit_sessions(
        &mut world,
        vec![s1.clone(), s2.clone(), s3.clone(), session("s4", "working")],
    );
    assert_played_channels(&mut world, &[Channel::Approval]);
    assert!(
        world.runtime_is_at_rest(),
        "coalescing uses wall-clock comparison only and arms no timer"
    );

    world.advance(Duration::from_millis(100));
    emit_asks(&mut world, "work", vec![open_ask("a_suppressed_1", "s1")]);
    assert!(world.take_played_sounds().is_empty());

    world.advance(Duration::from_millis(149));
    let mut s4_err = session("s4", "unknown");
    s4_err.state_reason = Some("program_error".into());
    emit_session(&mut world, s4_err);
    assert!(world.take_played_sounds().is_empty());

    world.advance(Duration::from_millis(1));
    emit_asks(
        &mut world,
        "work",
        vec![
            open_ask("a_suppressed_1", "s1"),
            open_ask("a_after_window", "s1"),
        ],
    );
    assert_played_channels(&mut world, &[Channel::Ask]);

    world.advance(Duration::from_millis(250));
    world.focus_window(true);
    emit_settings(
        &mut world,
        &[
            ("desktop_audio_enabled", "true"),
            (
                "desktop_audio_channels",
                r#"{"approval":{"when":"off"},"delegate_done":{"when":"always"}}"#,
            ),
        ],
    );
    let mut s5_del = session("s5", "working");
    s5_del.dispatcher_session_id = Some(attn_protocol::SessionID::new("s1"));
    s5_del.seed_id = Some("s-del".into());
    emit_session(&mut world, s5_del.clone());
    let mut s5_done = s5_del;
    s5_done.state = attn_protocol::SessionState::Idle;
    emit_sessions(
        &mut world,
        vec![
            session("s1", "working"),
            session("s2", "pending_approval"),
            s5_done,
        ],
    );
    assert_played_channels(&mut world, &[Channel::DelegateDone]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn packs_volume_and_custom_sound_fallback() {
    let mut world = start_audio_world(
        vec![session("s1", "working"), session("s2", "working")],
        vec![],
        &[
            ("desktop_audio_enabled", "true"),
            ("desktop_audio_pack", "crisp"),
            ("desktop_audio_volume", "0.4"),
        ],
        vec![],
    );
    world.focus_window(false);

    emit_session(&mut world, session("s1", "pending_approval"));
    assert_eq!(
        world.take_played_sounds(),
        [PlayRequest {
            channel: Channel::Approval,
            sound: SoundSource::BuiltIn {
                pack: BuiltInPack::Crisp,
                channel: Channel::Approval,
            },
            fallback: (BuiltInPack::Crisp, Channel::Approval),
            volume: 0.4,
        }]
    );

    world.advance(Duration::from_millis(250));
    emit_settings(
        &mut world,
        &[
            ("desktop_audio_enabled", "true"),
            ("desktop_audio_pack", "system"),
            ("desktop_audio_volume", "0.4"),
        ],
    );
    emit_session(&mut world, session("s2", "pending_approval"));
    assert_eq!(
        world.take_played_sounds(),
        [PlayRequest {
            channel: Channel::Approval,
            sound: SoundSource::System("Glass".into()),
            fallback: (BuiltInPack::Subtle, Channel::Approval),
            volume: 0.4,
        }]
    );

    let custom_dir = world.files().join("home").join("sounds");
    std::fs::create_dir_all(&custom_dir).unwrap();
    let custom_wav = custom_dir.join("ping.wav");
    std::fs::write(&custom_wav, b"RIFF0000WAVE").unwrap();

    world.advance(Duration::from_millis(250));
    emit_settings(
        &mut world,
        &[
            ("desktop_audio_enabled", "true"),
            ("desktop_audio_pack", "crisp"),
            ("desktop_audio_volume", "0.4"),
            (
                "desktop_audio_channels",
                r#"{"approval":{"when":"always","sound":"~/sounds/ping.wav","volume":0.9},"error":{"when":"always","sound":"/nonexistent/attn-missing-sound.wav"}}"#,
            ),
        ],
    );
    emit_session(&mut world, session("s1", "working"));
    emit_session(&mut world, session("s1", "pending_approval"));
    assert_eq!(
        world.take_played_sounds(),
        [PlayRequest {
            channel: Channel::Approval,
            sound: SoundSource::CustomFile(custom_wav),
            fallback: (BuiltInPack::Crisp, Channel::Approval),
            volume: 0.9,
        }]
    );

    world.advance(Duration::from_millis(250));
    let mut s2_err = session("s2", "unknown");
    s2_err.state_reason = Some("program_error".into());
    emit_session(&mut world, s2_err);
    assert_eq!(
        world.take_played_sounds(),
        [PlayRequest {
            channel: Channel::Error,
            sound: SoundSource::BuiltIn {
                pack: BuiltInPack::Crisp,
                channel: Channel::Error,
            },
            fallback: (BuiltInPack::Crisp, Channel::Error),
            volume: 0.4,
        }]
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn settings_sounds_wait_for_their_switch_then_edit_controls_and_preview_channels() {
    let initial = settings_map(&[(
        "desktop_audio_channels",
        r#"{"approval":{"when":"always","sound":"Glass","volume":0.85}}"#,
    )]);
    let current = Arc::new(Mutex::new(initial.clone()));
    let daemon = Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![work_profile("d1")]),
        desktops: Some(vec![desktop("d1", "a", "Work", vec![])]),
        settings: Some(initial.clone()),
        ..InitialStateMessage::new()
    });
    let kept = current.clone();
    daemon.on("set_setting", move |req| {
        let key = req["key"].as_str().unwrap_or_default().to_owned();
        let value = req["value"].as_str().unwrap_or_default().to_owned();
        let mut settings = kept.lock().unwrap();
        settings.insert(key.clone(), value);
        let snapshot = settings.clone();
        drop(settings);
        vec![
            message(SettingsUpdatedMessage {
                request_id: req["request_id"].as_str().map(str::to_owned),
                changed_key: Some(key),
                success: Some(true),
                ..SettingsUpdatedMessage::new()
            }),
            message(SettingsUpdatedMessage {
                settings: Some(snapshot),
                ..SettingsUpdatedMessage::new()
            }),
        ]
    });

    let mut world = World::start(daemon);
    world.focus_window(true);

    world.gesture(|app| app.key(chord(Action::UiOpenSettings)));
    press_key(&mut world, "settings.nav.hygiene");
    for (governed, press) in [
        (
            Target::role("radio-button").name("Crisp"),
            json!({"role": "radio-button", "name": "Crisp"}),
        ),
        (
            Target::key("settings.desktop-audio.volume.up"),
            json!({"key": "settings.desktop-audio.volume.up"}),
        ),
        (
            Target::key("settings.desktop-audio.channel.approval.focused"),
            json!({"key": "settings.desktop-audio.channel.approval.focused"}),
        ),
        (
            Target::key("settings.desktop-audio.test.approval"),
            json!({"key": "settings.desktop-audio.test.approval"}),
        ),
    ] {
        world.screen().get(governed);
        let _ = world.automate("press", json!({"target": press}));
        assert_eq!(*current.lock().unwrap(), initial, "{press} saved");
        assert!(world.take_played_sounds().is_empty(), "{press} played");
    }

    press_key(&mut world, "settings.feature.desktop_audio_enabled");
    assert_eq!(
        current
            .lock()
            .unwrap()
            .get("desktop_audio_enabled")
            .map(String::as_str),
        Some("true")
    );

    press_key(&mut world, "settings.search.field");
    world.gesture(|app| app.type_text("sound"));
    assert!(
        world
            .screen()
            .find(Target::key("settings.nav.hygiene"))
            .is_some()
    );
    press_key(&mut world, "settings.nav.hygiene");
    assert!(
        world
            .screen()
            .find(Target::key("settings.block.sounds"))
            .is_some()
    );

    world
        .automate(
            "press",
            json!({"target": {"role": "radio-button", "name": "Crisp"}}),
        )
        .unwrap();
    assert_eq!(
        current
            .lock()
            .unwrap()
            .get("desktop_audio_pack")
            .map(String::as_str),
        Some("crisp")
    );
    press_key(&mut world, "settings.desktop-audio.volume.up");
    assert_eq!(
        current
            .lock()
            .unwrap()
            .get("desktop_audio_volume")
            .map(String::as_str),
        Some("0.8")
    );
    assert_eq!(
        world
            .screen()
            .get(Target::key("settings.desktop-audio.volume.value"))
            .name
            .as_deref(),
        Some("80%")
    );

    press_key(
        &mut world,
        "settings.desktop-audio.channel.approval.focused",
    );
    let saved_channels: serde_json::Value = serde_json::from_str(
        current
            .lock()
            .unwrap()
            .get("desktop_audio_channels")
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        saved_channels["approval"],
        json!({"when": "focused", "sound": "Glass", "volume": 0.85})
    );

    press_key(&mut world, "settings.desktop-audio.test.approval");
    press_key(&mut world, "settings.desktop-audio.test.delegate_done");
    assert_eq!(
        world.take_played_sounds(),
        [
            PlayRequest {
                channel: Channel::Approval,
                sound: SoundSource::System("Glass".into()),
                fallback: (BuiltInPack::Crisp, Channel::Approval),
                volume: 0.85,
            },
            PlayRequest {
                channel: Channel::DelegateDone,
                sound: SoundSource::BuiltIn {
                    pack: BuiltInPack::Crisp,
                    channel: Channel::DelegateDone,
                },
                fallback: (BuiltInPack::Crisp, Channel::DelegateDone),
                volume: 0.8,
            },
        ]
    );

    world.gesture(|app| {
        app.key(KeyEvent {
            key: Key::Tab,
            mods: Mods::default(),
        })
    });
    world.advance(Duration::from_secs(31));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn settings_say_why_nothing_plays_until_the_computer_has_a_sound_player() {
    let mut world = start_audio_world(vec![], vec![], &[], vec![]);
    world.lack_sound_player(true);
    let said = |world: &World| {
        world
            .screen()
            .find(Target::key("settings.desktop-audio.no-player"))
            .is_some()
    };

    world.gesture(|app| app.key(chord(Action::UiOpenSettings)));
    press_key(&mut world, "settings.nav.hygiene");
    assert!(said(&world));

    world.lack_sound_player(false);
    press_key(&mut world, "settings.nav.general");
    press_key(&mut world, "settings.nav.hygiene");
    assert!(!said(&world));
}
