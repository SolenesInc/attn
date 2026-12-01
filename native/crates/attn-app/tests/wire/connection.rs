use std::time::Duration;

use attn_client::liveness::{DEADLINE, QUIET};
use attn_client::{Frame, KittyFormat};
use attn_protocol::{InitialStateMessage, PROTOCOL_VERSION};
use attn_testkit::{CLIENT_TOKEN, Daemon, Target, World};

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn refusal(world: &World) -> String {
    world
        .screen()
        .get(Target::key("connection.refused"))
        .name
        .unwrap_or_default()
}

#[test]
fn the_app_says_hello_with_its_token_and_shows_the_daemon_state() {
    let world = World::start(Daemon::scripted());

    let hello = world.daemon.sent_of("client_hello");
    let sent: Vec<_> = world
        .daemon
        .sent()
        .iter()
        .map(|r| r["cmd"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(
        sent,
        [
            "client_hello",
            "senders_get",
            "notification_list",
            "home_paths",
            "home_move_status",
            "set_terminal_theme",
            "set_client_presence"
        ],
        "the app says hello, then asks which program waits to pair, counts its notifications, lists the home's paths that don't work on its machine, reads the last home move, gives the daemon its terminal colors and says the user is at Home once the handshake completes"
    );
    let hello = &hello[0];
    assert_eq!(hello["client_kind"], "native-app");
    assert_eq!(hello["client_token"], CLIENT_TOKEN);
    assert_eq!(hello["version"], format!("protocol-{PROTOCOL_VERSION}"));
    assert_eq!(
        hello["capabilities"],
        serde_json::json!(["binary_pty_output", "kitty_images"])
    );
    let screen = world.screen();
    assert!(
        screen
            .find(Target::key("connection.reconnecting"))
            .is_none(),
        "no connection status once connected:\n{screen}"
    );
    assert!(screen.find(Target::role("main").name("Home")).is_some());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_lost_daemon_is_retried_from_one_second_up_to_five() {
    let mut world = World::start(Daemon::scripted());
    world.daemon.refuse_connections(true);

    world.daemon.disconnect();
    world.settle();

    assert!(
        world
            .screen()
            .find(Target::key("connection.reconnecting"))
            .is_some(),
        "{}",
        world.screen()
    );
    assert!(
        world
            .screen()
            .find(Target::role("main").name("Home"))
            .is_some(),
        "the last facts stay on screen while reconnecting"
    );
    for gap in [1000, 1500, 2250, 3375, 5000, 5000] {
        let attempts = world.daemon.attempts();
        world.advance(ms(gap - 1));
        assert_eq!(
            world.daemon.attempts(),
            attempts,
            "no retry before {gap} ms"
        );
        world.advance(ms(1));
        assert_eq!(world.daemon.attempts(), attempts + 1, "a retry at {gap} ms");
    }

    world.daemon.refuse_connections(false);
    world.advance(ms(5000));

    assert_eq!(world.daemon.sent_of("client_hello").len(), 2);
    assert!(
        world
            .screen()
            .find(Target::key("connection.reconnecting"))
            .is_none(),
        "{}",
        world.screen()
    );
    assert!(world.runtime_is_at_rest());
}

fn reconnecting(world: &World) -> Option<String> {
    world
        .screen()
        .find(Target::key("connection.reconnecting"))
        .map(|status| {
            assert_eq!(status.role, "status", "the line is announced as it appears");
            status.name.unwrap_or_default()
        })
}

#[test]
fn a_daemon_that_stops_answering_is_left_once_a_ping_goes_unanswered_and_reached_again() {
    let mut world = World::start(Daemon::scripted());
    world.advance(QUIET);
    assert_eq!(
        world.daemon.pings(),
        1,
        "a quiet link asks whether the daemon is there"
    );
    world.advance(QUIET);
    assert_eq!(
        world.daemon.pings(),
        2,
        "an answered ping keeps the connection, and the next asks a quiet spell later"
    );

    world.daemon.cut();
    world.advance(QUIET);
    world.advance(DEADLINE - ms(1));
    assert_eq!(
        reconnecting(&world),
        None,
        "no answer is missed before the deadline"
    );
    world.advance(ms(1));

    assert!(
        reconnecting(&world).is_some(),
        "the window says the daemon is not answering once the deadline passes:\n{}",
        world.screen()
    );
    world.advance(ms(1000));
    assert_eq!(
        world.daemon.connections(),
        2,
        "the app reconnects after its first retry"
    );
    assert_eq!(reconnecting(&world), None, "{}", world.screen());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_network_change_asks_the_daemon_at_once_and_a_cut_link_is_left_after_the_first_ask_s_deadline()
{
    let mut world = World::start(Daemon::scripted());
    world.network_changed();
    assert_eq!(
        world.daemon.pings(),
        1,
        "the app asks as soon as the network changes"
    );
    world.advance(QUIET - ms(1));
    assert_eq!(
        world.daemon.connections(),
        1,
        "an answered ping keeps the connection"
    );

    world.daemon.cut();
    world.network_changed();
    world.advance(DEADLINE / 2);
    world.network_changed();
    world.advance(DEADLINE / 2 - ms(1));
    assert_eq!(
        reconnecting(&world),
        None,
        "no answer is missed before the first ping's deadline"
    );
    world.advance(ms(1));

    assert!(reconnecting(&world).is_some(), "{}", world.screen());
    world.advance(ms(1000));
    assert_eq!(world.daemon.connections(), 2);
    assert_eq!(reconnecting(&world), None, "{}", world.screen());
}

#[test]
fn a_daemon_that_keeps_talking_is_never_pinged() {
    let mut world = World::start(Daemon::scripted());
    for _ in 0..6 {
        world.advance(QUIET - ms(1));
        world
            .daemon
            .emit(serde_json::json!({ "event": "an_event_this_build_skips" }));
        world.settle();
    }
    assert_eq!(
        world.daemon.pings(),
        0,
        "bytes from the daemon answer for it"
    );
}

#[test]
fn a_stopped_daemon_is_started_again_before_the_first_retry() {
    let mut world = World::start(Daemon::scripted());
    assert_eq!(
        world.daemon.starts(),
        1,
        "the app starts the daemon before connecting"
    );

    world.daemon.stop();
    world.settle();
    assert!(reconnecting(&world).is_some(), "{}", world.screen());
    world.advance(ms(999));
    assert_eq!(world.daemon.starts(), 1, "nothing starts before the retry");
    world.advance(ms(1));

    assert_eq!(world.daemon.starts(), 2);
    assert_eq!(world.daemon.sent_of("client_hello").len(), 2);
    assert_eq!(reconnecting(&world), None, "{}", world.screen());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_daemon_that_will_not_start_at_launch_says_why_and_is_started_once_it_can() {
    let daemon = Daemon::scripted();
    daemon.fail_starts(Some(
        "no attnd beside /Applications/attn.app/Contents/MacOS/attn-app",
    ));
    let mut world = World::start(daemon);

    let status = reconnecting(&world).expect("the window says the daemon is not answering");
    assert!(
        status.contains("starting it failed: no attnd beside /Applications/attn.app"),
        "{status}"
    );
    assert_eq!(
        world.daemon.attempts(),
        0,
        "no socket while the daemon cannot start"
    );
    world.daemon.fail_starts(None);
    world.advance(ms(1000));

    assert_eq!(world.daemon.sent_of("client_hello").len(), 1);
    assert_eq!(reconnecting(&world), None, "{}", world.screen());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_daemon_that_fails_to_restart_says_why_and_is_started_at_the_next_retry() {
    let mut world = World::start(Daemon::scripted());
    world
        .daemon
        .fail_starts(Some("the database migration failed"));

    world.daemon.stop();
    world.settle();
    world.advance(ms(1000));

    let status = reconnecting(&world).expect("the app says it is reconnecting");
    assert!(
        status.contains("starting it failed: the database migration failed"),
        "{status}"
    );
    world.daemon.fail_starts(None);
    world.advance(ms(1500));

    assert_eq!(world.daemon.starts(), 3);
    assert_eq!(reconnecting(&world), None, "{}", world.screen());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_reconnect_after_a_handshake_starts_over_at_one_second() {
    let mut world = World::start(Daemon::scripted());
    world.reconnect();

    world.daemon.disconnect();
    world.settle();
    world.advance(ms(999));
    assert_eq!(world.daemon.connections(), 2);
    world.advance(ms(1));

    assert_eq!(world.daemon.connections(), 3);
    assert!(
        world
            .screen()
            .find(Target::key("connection.reconnecting"))
            .is_none(),
        "{}",
        world.screen()
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_daemon_on_another_protocol_stops_the_app_with_both_versions() {
    let state = InitialStateMessage {
        protocol_version: Some("0ld".into()),
        ..InitialStateMessage::new()
    };
    let mut world = World::start(Daemon::scripted().state(state));

    let alert = refusal(&world);
    assert!(
        alert.contains(&format!(
            "The app speaks protocol {PROTOCOL_VERSION} and the daemon speaks 0ld"
        )),
        "{alert}"
    );
    world.advance(Duration::from_secs(60));
    assert_eq!(world.daemon.connections(), 1, "a mismatch is not retried");
    assert_eq!(
        world.daemon.starts(),
        1,
        "the daemon is not started again after a mismatch"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_daemon_of_another_instance_is_refused_before_the_hello() {
    let mut world = World::start(Daemon::scripted().instance("default"));

    let alert = refusal(&world);
    assert!(alert.contains(r#"This app belongs to instance "wire", but the daemon on its port serves instance "default""#), "{alert}");
    world.advance(Duration::from_secs(60));
    assert_eq!(
        world.daemon.attempts(),
        0,
        "the app never opens the daemon's socket"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_refused_token_stops_the_app_with_the_daemon_reason() {
    let mut world = World::start(Daemon::scripted().client_token("another-token"));

    let alert = refusal(&world);
    assert!(
        alert.contains("client_hello refused: client_token does not match"),
        "{alert}"
    );
    world.advance(Duration::from_secs(60));
    assert_eq!(
        world.daemon.connections(),
        1,
        "a refused token is not retried"
    );
}

#[test]
fn binary_frames_reach_the_terminal_side_decoded() {
    let mut world = World::start(Daemon::scripted());
    let mut pty = vec![0x01, 2];
    pty.extend_from_slice(b"t1");
    pty.extend_from_slice(&7u32.to_be_bytes());
    pty.extend_from_slice(b"hi");
    let mut image = vec![0x02, 2];
    image.extend_from_slice(b"t1");
    image.extend_from_slice(&9u32.to_be_bytes());
    image.extend_from_slice(&3u64.to_be_bytes());
    image.extend_from_slice(&1u32.to_be_bytes());
    image.extend_from_slice(&1u32.to_be_bytes());
    image.push(1);
    image.extend_from_slice(&[1, 2, 3, 4]);

    world.daemon.emit_frame(pty);
    world.daemon.emit_frame(vec![0x09, 1, b'x', 0]);
    world.daemon.emit_frame(image);
    world.settle();

    assert_eq!(
        world.take_frames(),
        [
            Frame::PtyOutput {
                terminal: "t1".into(),
                seq: 7,
                data: b"hi".to_vec()
            },
            Frame::KittyImage {
                terminal: "t1".into(),
                image: 9,
                generation: 3,
                width: 1,
                height: 1,
                format: KittyFormat::Rgba,
                pixels: vec![1, 2, 3, 4]
            },
        ]
    );
    assert_eq!(
        world.daemon.sent_of("client_hello").len(),
        1,
        "a bad frame does not cost the connection"
    );
}

#[test]
fn a_command_lost_with_a_hang_up_does_not_stall_the_reconnect() {
    let mut world = World::start(Daemon::scripted());

    world.daemon.disconnect();
    let _ = world
        .link()
        .send(&serde_json::json!({ "cmd": "get_settings" }));
    world.settle();
    world.advance(ms(1000));

    assert_eq!(world.daemon.connections(), 2);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_daemon_on_another_schema_shows_the_mismatch_even_when_its_state_does_not_decode() {
    let daemon = Daemon::scripted();
    daemon.on("client_hello", |_| {
        serde_json::json!({ "event": "initial_state", "protocol_version": "n3w", "sessions": "a shape this build cannot read" })
    });
    let world = World::start(daemon);

    let alert = refusal(&world);
    assert!(
        alert.contains(&format!(
            "The app speaks protocol {PROTOCOL_VERSION} and the daemon speaks n3w"
        )),
        "{alert}"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_missing_daemon_names_its_install_command_without_marks_and_its_path_as_written() {
    let daemon = Daemon::scripted();
    daemon.fail_starts(Some(
        "no attnd beside /Applications/attn-`canary`.app/Contents/MacOS/attn-app; install the app with make install INSTANCE=<name>",
    ));
    let world = World::start(daemon);

    let status = reconnecting(&world).expect("the window says the daemon is not answering");
    assert_eq!(
        status,
        "The daemon is not answering, and starting it failed: no attnd beside /Applications/attn-`canary`.app/Contents/MacOS/attn-app; install the app with make install INSTANCE=<name>. Retrying."
    );
}

const HEALTH_TIMEOUT: &str = "/home/user/.local/share/attn-ensure-paused/bin/attnd daemon ensure failed (exit status: 1): daemon ensure error: daemon pid 2875852 did not answer health (health_timeout=15s); left running; retry, or restart with `ATTN_INSTANCE=ensure-paused attn daemon stop` then `ATTN_INSTANCE=ensure-paused attn daemon ensure` in the same environment: Get \"http://127.0.0.1:41597/health\": context deadline exceeded (Client.Timeout exceeded while awaiting headers)";

fn shown(world: &World, key: &str) -> [f32; 4] {
    let rt = world.runtime();
    let said = rt
        .elements()
        .iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("no {key}"))
        .clone();
    let ink = said.text_ink.expect("a text");
    let within = |outer: [f32; 4], inner: [f32; 4]| {
        inner[0] + 0.5 >= outer[0]
            && inner[1] + 0.5 >= outer[1]
            && inner[0] + inner[2] <= outer[0] + outer[2] + 0.5
            && inner[1] + inner[3] <= outer[1] + outer[3] + 0.5
    };
    assert!(
        within(said.visible, said.rect) && within(said.rect, ink),
        "{key} shows in part: {:?} of {:?}, ink {ink:?}",
        said.visible,
        said.rect
    );
    said.rect
}

#[test]
fn an_unresponsive_daemon_s_reason_and_restart_commands_read_whole_at_the_smallest_window() {
    let state = InitialStateMessage {
        settings: Some([("uiScale".to_owned(), "1.5".to_owned())].into()),
        ..InitialStateMessage::new()
    };
    let mut world = World::start_sized(Daemon::scripted().state(state), (800.0, 600.0));
    world.daemon.fail_starts(Some(HEALTH_TIMEOUT));
    world.daemon.stop();
    world.settle();
    world.advance(ms(1000));
    let whole =
        format!("The daemon is not answering, and starting it failed: {HEALTH_TIMEOUT}. Retrying.");
    assert_eq!(reconnecting(&world).as_deref(), Some(whole.as_str()));
    let bar = world.rect("connection");
    let clamped = shown(&world, "connection.reconnecting");

    let details = world.screen().get(Target::key("connection.details"));
    assert_eq!(details.role, "button", "Details is one press away");
    world.gesture(|app| app.click(Target::key("connection.details")));

    let read = world
        .screen()
        .get(Target::key("whole.connection.reconnecting"))
        .name
        .unwrap_or_default();
    assert_eq!(read, whole);
    let whole_said = shown(&world, "whole.connection.reconnecting");
    assert!(
        whole_said[3] * whole_said[2] > clamped[3] * clamped[2] * 1.5,
        "Details shows more of the reason than the bar's lines: {whole_said:?} against {clamped:?}"
    );
    assert_eq!(world.rect("connection"), bar, "Details changed the bar");

    world.daemon.fail_starts(None);
    world.advance(ms(1500));
    let screen = world.screen();
    assert!(
        screen.find(Target::key("connection")).is_none()
            && screen.find(Target::key("connection.whole")).is_none(),
        "the banner and its Details close once the daemon answers:\n{screen}"
    );
    assert!(world.runtime_is_at_rest());
}

fn home_unreachable(world: &World) -> Option<String> {
    world
        .screen()
        .find(Target::key("connection.home-unreachable"))
        .map(|alert| alert.name.unwrap_or_default())
}

#[test]
fn a_home_the_daemon_cannot_reach_is_named_with_its_reason_until_it_answers() {
    let away = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let daemon = Daemon::scripted();
    let answering = away.clone();
    daemon.on("client_hello", move |_| {
        if answering.load(std::sync::atomic::Ordering::SeqCst) {
            serde_json::json!({
                "event": "home_unreachable", "home": "oma", "state": "dialing",
                "reason": "ssh: connect to host oma port 22: No route to host",
            })
        } else {
            attn_testkit::message(InitialStateMessage {
                protocol_version: Some(PROTOCOL_VERSION.into()),
                ..InitialStateMessage::new()
            })
        }
    });
    let mut world = World::start(daemon);

    let alert = home_unreachable(&world).expect("the window says the home is unreachable");
    assert!(
        alert.contains("Can\u{2019}t reach oma")
            && alert.contains("ssh: connect to host oma port 22: No route to host"),
        "{alert}"
    );
    assert!(
        world
            .screen()
            .find(Target::role("main").name("Home"))
            .is_none(),
        "no shell while the home is unreachable:\n{}",
        world.screen()
    );

    world.gesture(|app| app.press("r"));
    assert_eq!(
        world.daemon.sent_of("retry_home").len(),
        1,
        "R asks the daemon to dial its home now"
    );
    world.gesture(|app| app.click(Target::key("connection.home-unreachable.retry")));
    assert_eq!(
        world.daemon.sent_of("retry_home").len(),
        2,
        "Retry asks the same"
    );

    world.daemon.disconnect();
    world.settle();
    assert!(
        home_unreachable(&world).is_some()
            && world
                .screen()
                .find(Target::key("connection.reconnecting"))
                .is_none(),
        "the screen stays while the app connects again:\n{}",
        world.screen()
    );
    world.advance(ms(1000));
    assert_eq!(
        world.daemon.sent_of("client_hello").len(),
        2,
        "the app connects again a second after the daemon closes"
    );

    away.store(false, std::sync::atomic::Ordering::SeqCst);
    world.daemon.disconnect();
    world.settle();
    world.advance(ms(1000));
    assert_eq!(home_unreachable(&world), None, "{}", world.screen());
    assert!(
        world
            .screen()
            .find(Target::role("main").name("Home"))
            .is_some(),
        "{}",
        world.screen()
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_home_lost_on_a_desktop_with_tiles_leaves_no_shelf_to_click() {
    use super::sidebar::{desktop, pane, session, state};
    let away = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let daemon = Daemon::scripted();
    let answering = away.clone();
    daemon.on("client_hello", move |_| {
        if answering.load(std::sync::atomic::Ordering::SeqCst) {
            serde_json::json!({"event": "home_unreachable", "home": "oma", "state": "dialing"})
        } else {
            attn_testkit::message(InitialStateMessage {
                protocol_version: Some(PROTOCOL_VERSION.into()),
                ..state(
                    vec![session("s-a", "working"), session("s-b", "idle")],
                    vec![desktop(
                        "d1",
                        "a",
                        "",
                        vec![pane("d1", "a", "s-a"), pane("d1", "b", "s-b")],
                    )],
                )
            })
        }
    });
    let mut world = World::start(daemon);
    assert!(
        world.screen().find(Target::key("shelf.slot")).is_some(),
        "the shelf shows the desktop's tiles while connected:\n{}",
        world.screen()
    );
    world.gesture(|app| app.key(super::sidebar::chord(attn_app::Action::UiCommandPalette)));

    away.store(true, std::sync::atomic::Ordering::SeqCst);
    world.daemon.disconnect();
    world.settle();
    world.advance(ms(1000));

    assert!(home_unreachable(&world).is_some(), "{}", world.screen());
    assert!(
        world.screen().find(Target::key("shelf.slot")).is_none(),
        "no shelf to click while the home is away:\n{}",
        world.screen()
    );
}

const BUILD_REFUSAL: &str = "daemon d-d2820b7d runs build 0.16.1 (source git:a25a05a, protocol e4f7a94); daemon d-6ec1676f runs build 0.16.0 (source git:9f0c1e2, protocol 77b0d3a)";

/// The app on a machine whose home answers \`dial\` and refuses it for \`refusal\`, with this machine's daemon
/// keeping a home update run in \`phase\` with \`rows\`, and a shell of its own when \`terminal\`.
fn away_with(
    dial: &str,
    refusal: Option<&'static str>,
    phase: &str,
    rows: serde_json::Value,
    terminal: bool,
) -> (World, Option<tempfile::TempDir>) {
    let home = Daemon::scripted();
    let dial = dial.to_owned();
    home.on("client_hello", move |_| {
        serde_json::json!({"event": "home_unreachable", "home": "oma", "state": dial, "reason": BUILD_REFUSAL, "refusal": refusal})
    });
    let mut initial: InitialStateMessage = serde_json::from_value(serde_json::json!({
        "event": "initial_state",
        "protocol_version": PROTOCOL_VERSION,
        "daemon_instance_id": "laptop-daemon",
        "update_run": {
            "id": "h1", "install_kind": "home", "phase": phase, "log_path": "/tmp/h1.log",
            "target_build": "0.16.1 (source git:0.16.1, protocol p)",
            "requesters": [], "outposts": rows,
        },
    }))
    .unwrap();
    if terminal {
        initial.sessions = Some(vec![attn_protocol::Session {
            id: "here".into(),
            label: "here".into(),
            agent: "shell".into(),
            state: "idle".into(),
            directory: "/tmp/here".into(),
            profile_id: "work".into(),
            ..attn_protocol::Session::default()
        }]);
        initial.terminal_bindings = Some(vec![attn_protocol::TerminalBinding {
            ask_id: None,
            move_check: None,
            chat_sign_in: None,
            session_id: "here".into(),
            terminal_id: "rl".into(),
        }]);
    }
    let machine = Daemon::of_this_machine(&home).state(initial);
    machine.on("start_update", |_| ());
    let daemon = home.relaying_to("laptop-id", "oma");
    if !terminal {
        return (
            World::start_relaying(daemon, machine, (1400.0, 900.0)),
            None,
        );
    }
    let dir = tempfile::tempdir().expect("a folder for the app's data");
    drop(World::start_with_data_dir(
        Daemon::scripted().state(InitialStateMessage {
            protocol_version: Some(PROTOCOL_VERSION.into()),
            selected_profile_id: Some("work".into()),
            profiles: Some(vec![attn_protocol::Profile {
                id: "work".into(),
                name: "Work".into(),
                ..attn_protocol::Profile::default()
            }]),
            ..InitialStateMessage::new()
        }),
        dir.path().to_path_buf(),
    ));
    let world =
        World::start_relaying_in(daemon, machine, (1400.0, 900.0), dir.path().to_path_buf());
    (world, Some(dir))
}

fn away_with_machine_run(rows: serde_json::Value) -> World {
    away_with("refused", None, "failed", rows, false).0
}

fn unreachable_home_rows() -> serde_json::Value {
    serde_json::json!([
        {"id": "home", "name": "oma", "role": "home", "state": "failed", "build": "0.16.0 (source git:0.16.0, protocol p)",
         "reason": "unreachable", "detail": "ssh: Connection timed out", "action": "Update"},
        {"id": "laptop-id", "name": "laptop", "role": "app_machine", "state": "done", "build": "0.16.1 (source git:0.16.1, protocol p)"},
    ])
}

fn named_key(world: &World, key: &str) -> Option<String> {
    world.screen().find(Target::key(key)).and_then(|n| n.name)
}

#[test]
fn an_app_machine_its_home_refuses_shows_its_failed_update_and_update_asks_its_own_daemon() {
    let mut world = away_with_machine_run(serde_json::json!([
        {"id": "home", "name": "oma", "role": "home", "state": "failed", "build": "0.16.0 (source git:0.16.0, protocol p)",
         "reason": "unreachable", "detail": "ssh: Connection timed out", "action": "Update"},
        {"id": "laptop-id", "name": "laptop", "role": "app_machine", "state": "done", "build": "0.16.1 (source git:0.16.1, protocol p)"},
    ]));
    assert!(home_unreachable(&world).is_some(), "{}", world.screen());
    assert_eq!(
        named_key(&world, "connection.home-unreachable.update").as_deref(),
        Some("Update failed: oma: unreachable.")
    );
    assert_eq!(
        named_key(&world, "connection.home-unreachable.update-note").as_deref(),
        Some("ssh: Connection timed out")
    );
    world.gesture(|app| app.click(Target::key("connection.home-unreachable.update-action")));
    let machine = world.machine.as_ref().expect("this machine's daemon");
    assert_eq!(
        machine.sent_of("start_update").len(),
        1,
        "Update goes to this machine's own daemon"
    );
    assert!(world.daemon.sent_of("start_update").is_empty());
}

#[test]
fn an_app_machine_on_a_release_behind_its_home_opens_the_release_from_cant_reach() {
    let page = "https://github.com/victorarias/attn/releases/tag/v0.16.2";
    let mut world = away_with_machine_run(serde_json::json!([
        {"id": "home", "name": "oma", "role": "home", "state": "done", "build": "0.16.2 (source git:0.16.2, protocol p)"},
        {"id": "laptop-id", "name": "laptop", "role": "app_machine", "state": "failed", "build": "0.16.1 (source git:0.16.1, protocol p)",
         "reason": "behind", "detail": "oma runs a newer build", "action": page},
    ]));
    assert_eq!(
        named_key(&world, "connection.home-unreachable.update").as_deref(),
        Some(format!("{} is behind oma.", super::this_machine_title()).as_str())
    );
    assert_eq!(
        named_key(&world, "connection.home-unreachable.update-action").as_deref(),
        Some("Open release")
    );
    world.gesture(|app| app.click(Target::key("connection.home-unreachable.update-action")));
    assert_eq!(world.opened_links(), vec![page.to_owned()]);
}

#[test]
fn a_machine_showing_its_own_terminals_while_its_home_refuses_it_bands_its_failed_update() {
    let (mut world, _data) = away_with("refused", None, "failed", unreachable_home_rows(), true);
    assert!(home_unreachable(&world).is_none(), "{}", world.screen());
    assert_eq!(
        named_key(&world, "update-run.text").as_deref(),
        Some("Update failed: oma: unreachable."),
        "{}",
        world.screen()
    );
    world.gesture(|app| app.click(Target::key("update-run.action")));
    let machine = world.machine.as_ref().expect("this machine's daemon");
    assert_eq!(machine.sent_of("start_update").len(), 1);
}

/// The run this machine's daemon keeps while its home refuses its build: the home answered, and
/// this machine offers Update.
fn build_difference_rows() -> serde_json::Value {
    serde_json::json!([
        {"id": "home", "name": "oma", "role": "home", "state": "done", "build": "0.16.0 (source git:0.16.0, protocol p)"},
        {"id": "laptop-id", "name": "laptop", "role": "app_machine", "state": "skipped", "build": "0.16.1 (source git:0.16.1, protocol p)",
         "detail": "oma runs another build", "action": "Update"},
    ])
}

#[test]
fn a_home_that_refuses_this_machine_s_build_shows_the_update_band_alone() {
    let (mut world, _data) = away_with(
        "refused",
        Some("build"),
        "failed",
        build_difference_rows(),
        true,
    );
    let screen = world.screen();
    assert!(
        screen.find(Target::key("connection")).is_none()
            && !screen.to_string().contains("d-d2820b7d"),
        "no band repeats the refusal with the daemons' ids:\n{screen}"
    );
    assert_eq!(
        named_key(&world, "update-run.text").as_deref(),
        Some("oma runs another build."),
        "{screen}"
    );
    assert_eq!(
        named_key(&world, "update-run.note").as_deref(),
        Some(format!("oma 0.16.0 · {} 0.16.1", super::this_machine()).as_str())
    );
    world.gesture(|app| app.click(Target::key("update-run.action")));
    let machine = world.machine.as_ref().expect("this machine's daemon");
    assert_eq!(machine.sent_of("start_update").len(), 1);

    world.gesture(|app| app.click(Target::key("update-run.dismiss")));
    assert!(
        named_key(&world, "connection.home-lost")
            .is_some_and(|said| said.contains("oma refused this machine: daemon d-d2820b7d")),
        "with the update band dismissed, the refusal says why the home is away:\n{}",
        world.screen()
    );
}

#[test]
fn a_home_that_refuses_this_machine_for_another_reason_keeps_its_band_beside_the_update() {
    let (world, _data) = away_with(
        "refused",
        Some("removed"),
        "failed",
        build_difference_rows(),
        true,
    );
    assert!(
        named_key(&world, "connection.home-lost").is_some()
            && named_key(&world, "update-run.text").is_some(),
        "{}",
        world.screen()
    );
}

#[test]
fn a_home_that_refuses_this_machine_s_build_without_an_update_to_show_keeps_its_band() {
    let (world, _data) = away_with(
        "refused",
        Some("build"),
        "done",
        build_difference_rows(),
        true,
    );
    assert!(
        named_key(&world, "connection.home-lost")
            .is_some_and(|said| said.contains("refused this machine")),
        "with no update to show, the refusal alone says why:\n{}",
        world.screen()
    );
}

#[test]
fn a_home_that_refuses_this_machine_s_build_keeps_its_band_beside_a_run_that_does_not_name_the_home()
 {
    let (world, _data) = away_with(
        "refused",
        Some("build"),
        "failed",
        serde_json::json!([
            {"id": "laptop-id", "name": "laptop", "role": "app_machine", "state": "done", "build": "0.16.1 (source git:0.16.1, protocol p)"},
        ]),
        true,
    );
    assert!(
        named_key(&world, "connection.home-lost")
            .is_some_and(|said| said.contains("refused this machine")),
        "{}",
        world.screen()
    );
}

#[test]
fn cant_reach_a_home_that_refuses_this_machine_s_build_says_it_once() {
    let (world, _) = away_with(
        "refused",
        Some("build"),
        "failed",
        build_difference_rows(),
        false,
    );
    let alert = home_unreachable(&world).expect("the window says the home is unreachable");
    assert!(
        !world.screen().to_string().contains("d-d2820b7d"),
        "{alert}\n{}",
        world.screen()
    );
    assert_eq!(
        named_key(&world, "connection.home-unreachable.update").as_deref(),
        Some("oma runs another build.")
    );
}

#[test]
fn a_home_that_is_only_offline_shows_no_update_the_machine_finished_before() {
    let (world, _) = away_with(
        "dialing",
        None,
        "done",
        serde_json::json!([
            {"id": "home", "name": "oma", "role": "home", "state": "done", "build": "0.16.1 (source git:0.16.1, protocol p)"},
            {"id": "laptop-id", "name": "laptop", "role": "app_machine", "state": "done", "build": "0.16.1 (source git:0.16.1, protocol p)"},
        ]),
        false,
    );
    assert!(home_unreachable(&world).is_some(), "{}", world.screen());
    assert_eq!(
        named_key(&world, "connection.home-unreachable.update"),
        None
    );
}

#[test]
fn update_the_machine_refuses_says_why() {
    let mut world = away_with_machine_run(unreachable_home_rows());
    world
        .machine
        .as_ref()
        .expect("this machine's daemon")
        .on("start_update", |_| {
            attn_testkit::message(attn_protocol::StartUpdateResultMessage {
                success: false,
                error: Some(
                    "this machine updates its home only after the home refused its build".into(),
                ),
                ..attn_protocol::StartUpdateResultMessage::new()
            })
        });
    world.gesture(|app| app.click(Target::key("connection.home-unreachable.update-action")));
    assert!(
        world
            .screen()
            .to_string()
            .contains("only after the home refused its build"),
        "{}",
        world.screen()
    );
}

#[test]
fn a_machine_behind_a_home_built_from_a_changed_worktree_says_to_build_it_there() {
    let world = away_with_machine_run(serde_json::json!([
        {"id": "home", "name": "oma", "role": "home", "state": "done", "build": "0.16.2 (source tree:abc, protocol p)"},
        {"id": "laptop-id", "name": "laptop", "role": "app_machine", "state": "failed", "build": "0.16.1 (source git:0.16.1, protocol p)",
         "reason": "behind", "detail": "oma runs a newer build; build it again from the changed worktree that built it"},
    ]));
    assert_eq!(
        named_key(&world, "connection.home-unreachable.update-note").as_deref(),
        Some("oma runs a newer build; build it again from the changed worktree that built it")
    );
    assert_eq!(
        named_key(&world, "connection.home-unreachable.update-action"),
        None
    );
}

fn away_after_a_move(step: &'static str) -> World {
    let daemon = Daemon::scripted();
    daemon.on("client_hello", |_| {
        serde_json::json!({"event": "home_unreachable", "home": "oma", "state": "dialing", "reason": "connection refused"})
    });
    daemon.on("home_move_status", move |_| {
        serde_json::json!({"event": "home_move_result", "success": true, "home_move": {
            "id": "m-1", "side": "from", "step": step, "from": "laptop", "to": "oma", "checks": [], "paths": [],
        }})
    });
    daemon.on("home_move_rollback", |_| {
        serde_json::json!({"event": "home_move_result", "success": true, "home_move": {
            "id": "m-1", "side": "from", "step": "rolling-back", "from": "laptop", "to": "oma", "checks": [], "paths": [],
        }})
    });
    World::start(daemon)
}

#[test]
fn a_home_that_did_not_start_after_a_move_offers_to_roll_the_move_back() {
    let mut world = away_after_a_move("applied");
    let screen = world.screen();
    let offer = screen
        .find(Target::key("connection.home-unreachable.move"))
        .unwrap_or_else(|| panic!("no rollback offer:\n{screen}"));
    assert!(
        screen
            .descendants(Target::key("connection.home-unreachable.move"))
            .iter()
            .any(|node| node.name.as_deref()
                == Some("The home moved to oma, and this machine has not reached it since. Roll back makes this machine the home again; oma sets aside what it did as the home.")),
        "{offer:?}\n{screen}"
    );
    world.gesture(|app| app.click(Target::key("connection.home-unreachable.roll-back")));
    assert_eq!(world.daemon.sent_of("home_move_rollback").len(), 1);
    assert!(
        world
            .screen()
            .find(Target::key("connection.home-unreachable.roll-back"))
            .is_none(),
        "a move rolling back is not offered again:\n{}",
        world.screen()
    );
}

#[test]
fn a_roll_back_the_home_refuses_shows_why_beside_its_offer() {
    let mut world = away_after_a_move("applied");
    world.daemon.on("home_move_rollback", |_| {
        serde_json::json!({"event": "home_move_result", "success": false, "error": "move m-1 is done; run attn home move to bring the home back"})
    });
    world.gesture(|app| app.click(Target::key("connection.home-unreachable.roll-back")));
    assert_eq!(
        named_key(&world, "connection.home-unreachable.roll-back-failed").as_deref(),
        Some("move m-1 is done; run attn home move to bring the home back"),
        "{}",
        world.screen()
    );
}

#[test]
fn a_move_the_new_home_took_over_is_not_offered_for_rollback() {
    let world = away_after_a_move("done");
    assert!(home_unreachable(&world).is_some(), "{}", world.screen());
    assert!(
        world
            .screen()
            .find(Target::key("connection.home-unreachable.roll-back"))
            .is_none(),
        "{}",
        world.screen()
    );
}
