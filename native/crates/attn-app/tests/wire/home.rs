use std::time::Duration;

use attn_protocol::{InitialStateMessage, Session};
use attn_testkit::{Daemon, Target, WALL_START_MS, World};

use super::asks::{ask, cache_store};
use super::bots::{bot, bot_session, with_bots};
use super::queue::{ago, changes, one_desktop, sent_ids, snoozed, turn};
use super::sidebar::session;

const QUEUE: [(&str, &str); 1] = [("queue_mode_enabled", "true")];

fn agent(id: &str, state: &str) -> Session {
    session(id, state)
}

fn home(sessions: Vec<Session>, settings: &[(&str, &str)]) -> World {
    let mut message: InitialStateMessage = one_desktop(sessions);
    message.settings = Some(
        settings
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
    );
    World::start(Daemon::scripted().state(message))
}

/// The agents a home group lists, top to bottom.
fn rows_in(world: &World, group: &str) -> Vec<String> {
    world
        .screen()
        .children(Target::key(format!("home.group.{group}")))
        .into_iter()
        .filter_map(|n| n.key?.strip_prefix("home.session.").map(str::to_owned))
        .collect()
}

fn has(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

fn text_of(world: &World, key: &str) -> String {
    let node = world.screen().get(Target::key(key));
    node.name.or(node.value).unwrap_or_default()
}

fn with_activity(id: &str, minutes_ago: i64) -> Session {
    Session {
        activity: Some("running the frontend test suite".into()),
        activity_at: Some(ago(minutes_ago)),
        ..agent(id, "working")
    }
}

fn expand_snoozed(world: &mut World) {
    world.gesture(|app| app.click(Target::key("home.group.snoozed.toggle")));
}

fn checked(world: &World, key: &str) -> bool {
    world
        .screen()
        .get(Target::key(key))
        .states
        .iter()
        .any(|s| s == "checked")
}

#[test]
fn with_the_queue_off_home_groups_sessions_only_by_what_they_are_doing() {
    let world = home(
        vec![
            agent("busy", "working"),
            agent("asking", "pending_approval"),
            agent("also-asking", "pending_approval"),
            agent("loop", "scheduled"),
            agent("restartable", "recoverable"),
            turn("owed", 60),
        ],
        &[],
    );

    assert_eq!(rows_in(&world, "working"), ["busy"]);
    assert_eq!(rows_in(&world, "pending"), ["asking", "also-asking"]);
    assert_eq!(rows_in(&world, "scheduled"), ["loop"]);
    assert_eq!(rows_in(&world, "recoverable"), ["restartable"]);
    assert_eq!(rows_in(&world, "waiting"), ["owed"]);
    assert!(!has(&world, "home.group.turns"));
    assert!(!has(&world, "home.settled"));
    assert!(!has(&world, "home.all-settled"));
}

#[test]
fn home_lists_an_idle_bot_as_waiting_while_a_question_that_it_brought_is_open() {
    let mut initial = with_bots(
        one_desktop(vec![
            bot_session("s-ledger", "ledger", "Ledger", "idle"),
            bot_session("s-scout", "scout", "Scout", "idle"),
        ]),
        true,
    );
    initial.bots = Some(vec![
        bot("ledger", "Ledger", "s-ledger"),
        bot("scout", "Scout", "s-scout"),
    ]);
    let which = cache_store().parts;
    initial.asks = Some(vec![ask("a-1", "s-ledger", "Which one?", 1, which)]);
    let world = World::start(Daemon::scripted().state(initial));
    assert_eq!(rows_in(&world, "waiting"), ["s-ledger"]);
    assert_eq!(rows_in(&world, "idle"), ["s-scout"]);
}

#[test]
fn an_activity_line_shows_beside_a_name_that_has_one_and_turns_stale_once_it_stops_being_refreshed()
{
    let mut world = home(vec![with_activity("s1", 0), agent("s2", "working")], &[]);
    assert_eq!(
        text_of(&world, "home.session.s1.activity"),
        "running the frontend test suite"
    );
    assert!(!has(&world, "home.session.s2.activity"));

    world.advance(Duration::from_secs(16 * 60));

    let at = rune::time::LocalTime::at(WALL_START_MS);
    assert_eq!(
        text_of(&world, "home.session.s1.activity"),
        format!(
            "running the frontend test suite, as of {}:{:02}",
            at.hour, at.minute
        )
    );
}

#[test]
fn in_queue_flow_home_leads_with_the_owed_turns_oldest_first_and_keeps_them_out_of_the_state_groups()
 {
    let world = home(
        vec![
            Session {
                state: attn_protocol::SessionState::WaitingInput,
                ..turn("newer", 10)
            },
            Session {
                state: attn_protocol::SessionState::PendingApproval,
                ..turn("older", 60)
            },
            agent("settled-but-waiting", "waiting_input"),
        ],
        &QUEUE,
    );

    assert_eq!(rows_in(&world, "turns"), ["older", "newer"]);
    assert_eq!(rows_in(&world, "waiting"), ["settled-but-waiting"]);
    assert!(has(&world, "home.settled"));
    assert!(!has(&world, "home.all-settled"));
    assert_eq!(text_of(&world, "home.session.older.when"), "1h");
}

#[test]
fn home_offers_to_follow_only_once_the_last_turn_settles_and_then_follows_the_next_until_switched_off()
 {
    let mut world = home(vec![turn("s1", 60), agent("s2", "working")], &QUEUE);
    assert!(!has(&world, "home.follow"));
    world.gesture(|app| app.click(Target::key("home.session.s1")));
    changes(&mut world, agent("s1", "waiting_input"));
    assert_eq!(
        world
            .screen()
            .get(Target::key("sidebar.home"))
            .value
            .as_deref(),
        Some("current")
    );
    assert!(checked(&world, "home.follow"));

    world.gesture(|app| app.click(Target::key("home.follow")));
    assert!(!checked(&world, "home.follow"));
    changes(&mut world, turn("s2", 0));

    assert_eq!(sent_ids(&world, "desktop_show_session"), ["s1"]);
}

#[test]
fn snoozed_agents_sit_in_a_collapsed_group_listing_each_wake_time_soonest_first_until_the_snooze_lapses()
 {
    let mut world = home(
        vec![
            Session {
                state: attn_protocol::SessionState::Idle,
                ..snoozed("back-later", 24 * 60 + 45)
            },
            Session {
                state: attn_protocol::SessionState::Working,
                ..snoozed("back-sooner", 24 * 60)
            },
            agent("running", "working"),
            Session {
                turn_snoozed_until: Some(ago(1)),
                ..agent("unsnoozed", "working")
            },
        ],
        &QUEUE,
    );
    assert_eq!(rows_in(&world, "working"), ["running", "unsnoozed"]);
    assert_eq!(
        world
            .screen()
            .get(Target::key("home.group.snoozed.toggle"))
            .states,
        ["collapsed"]
    );
    assert!(!has(&world, "home.session.back-later"));

    expand_snoozed(&mut world);

    assert_eq!(rows_in(&world, "snoozed"), ["back-sooner", "back-later"]);
    assert!(text_of(&world, "home.session.back-sooner.when").starts_with("tomorrow "));
    assert!(has(&world, "home.session.back-sooner.unsnooze"));
}
