use std::time::Duration;

use attn_testkit::{Daemon, Target, World};
use serde_json::{Value, json};

use super::queue::one_desktop;
use super::sidebar::session;

const HEARTBEAT: Duration = Duration::from_secs(30);

fn launch() -> World {
    World::start(Daemon::scripted().state(one_desktop(vec![session("s1", "working")])))
}

fn reports(world: &World) -> Vec<Value> {
    world.daemon.sent_of("set_client_presence")
}

#[test]
fn reports_that_home_is_on_screen_as_soon_as_it_connects_and_keeps_reporting_while_nothing_changes()
{
    let mut world = launch();
    assert_eq!(
        reports(&world),
        [json!({
            "cmd": "set_client_presence",
            "visible": true,
            "dashboard_visible": true,
            "system_idle_seconds": 0.0,
            "screen_locked": false
        })]
    );

    world.advance(HEARTBEAT);
    world.advance(HEARTBEAT);

    assert_eq!(reports(&world).len(), 3);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn reports_again_on_each_new_connection() {
    let mut world = launch();

    world.reconnect();

    assert_eq!(reports(&world).len(), 2);
}

#[test]
fn reports_the_moment_the_window_is_hidden_without_waiting_for_the_heartbeat() {
    let mut world = launch();

    world.cover(true);

    assert_eq!(
        reports(&world)[1..],
        [json!({
            "cmd": "set_client_presence",
            "visible": false,
            "dashboard_visible": true,
            "system_idle_seconds": 0.0,
            "screen_locked": false
        })]
    );
}

#[test]
fn reports_leaving_home_for_an_agent() {
    let mut world = launch();

    world.gesture(|app| app.click(Target::key("home.session.s1")));

    assert_eq!(
        reports(&world).last().unwrap(),
        &json!({
            "cmd": "set_client_presence",
            "visible": true,
            "dashboard_visible": false,
            "idle_seconds": 0.0,
            "system_idle_seconds": 0.0,
            "screen_locked": false
        })
    );
}

#[test]
fn says_how_long_the_user_has_been_idle_only_once_it_has_seen_input() {
    let mut world = launch();
    world.gesture(|app| app.move_to((400.0, 300.0)));

    world.advance(HEARTBEAT);

    let reports = reports(&world);
    assert!(reports[0].get("idle_seconds").is_none());
    assert_eq!(reports.last().unwrap()["idle_seconds"], json!(30.0));
}

#[test]
fn collapses_a_burst_of_input_into_a_single_report() {
    let mut world = launch();
    world.advance(Duration::from_secs(11));
    let before = reports(&world).len();

    world.gesture(|app| {
        for x in 0..20 {
            app.move_to((400.0 + x as f32, 300.0));
        }
    });

    assert_eq!(reports(&world).len() - before, 1);
    assert_eq!(reports(&world).last().unwrap()["idle_seconds"], json!(0.0));
}

#[test]
fn reports_the_first_input_after_a_heartbeat_at_once_and_holds_later_input_for_ten_seconds() {
    let mut world = launch();
    world.advance(HEARTBEAT + Duration::from_secs(2));
    let after_heartbeat = reports(&world).len();

    world.gesture(|app| app.move_to((400.0, 300.0)));
    let first = reports(&world)[after_heartbeat..].to_vec();
    assert_eq!(first.len(), 1, "{first:?}");
    assert_eq!(first[0]["idle_seconds"], json!(0.0));

    world.advance(Duration::from_secs(9));
    world.gesture(|app| app.move_to((410.0, 300.0)));
    assert_eq!(reports(&world).len(), after_heartbeat + 1);

    world.advance(Duration::from_secs(1));
    world.gesture(|app| app.move_to((420.0, 300.0)));
    assert_eq!(reports(&world).len(), after_heartbeat + 2);
    assert_eq!(reports(&world).last().unwrap()["idle_seconds"], json!(0.0));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn every_report_says_how_long_the_computer_has_been_idle_and_whether_its_screen_is_locked() {
    let mut world = launch();

    world.advance(HEARTBEAT);
    world.cover(true);

    for report in reports(&world) {
        assert!(report["system_idle_seconds"].is_f64(), "{report}");
        assert!(report["screen_locked"].is_boolean(), "{report}");
    }
    assert_eq!(
        reports(&world).last().unwrap()["system_idle_seconds"],
        json!(30.0)
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn input_in_another_app_reaches_the_daemon_at_the_next_heartbeat() {
    let mut world = launch();
    world.advance(HEARTBEAT);
    world.advance(Duration::from_secs(20));
    let before = reports(&world).len();

    world.input_elsewhere();
    assert_eq!(reports(&world).len(), before, "the app hears nothing of it");

    world.advance(Duration::from_secs(10));

    let reports = reports(&world);
    assert_eq!(reports.len(), before + 1);
    let heartbeat = reports.last().unwrap();
    assert_eq!(heartbeat["system_idle_seconds"], json!(10.0));
    assert!(heartbeat.get("idle_seconds").is_none(), "{heartbeat}");
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_lock_reaches_the_daemon_at_the_next_report_and_an_unlock_at_the_one_after() {
    let mut world = launch();

    world.lock_screen(true);
    world.advance(HEARTBEAT);
    assert_eq!(
        reports(&world).last().unwrap()["screen_locked"],
        json!(true)
    );

    world.lock_screen(false);
    world.advance(HEARTBEAT);
    assert_eq!(
        reports(&world).last().unwrap()["screen_locked"],
        json!(false)
    );
    assert!(world.runtime_is_at_rest());
}
