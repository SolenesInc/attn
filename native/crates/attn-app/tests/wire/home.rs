use std::collections::BTreeMap;
use std::time::Duration;

use attn_protocol::{AutomationProvenance, InitialStateMessage, Session, SettingsUpdatedMessage};
use attn_testkit::{Daemon, Target, WALL_START_MS, World};

use super::queue::{ago, changes, crew, one_desktop, sent_ids, snoozed, turn};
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
fn home_groups_sessions_by_what_they_are_doing() {
    let world = home(
        vec![
            agent("busy", "working"),
            agent("asking", "pending_approval"),
            agent("also-asking", "pending_approval"),
            agent("loop", "scheduled"),
            agent("restartable", "recoverable"),
        ],
        &[],
    );

    assert_eq!(rows_in(&world, "working"), ["busy"]);
    assert_eq!(rows_in(&world, "pending"), ["asking", "also-asking"]);
    assert_eq!(rows_in(&world, "scheduled"), ["loop"]);
    assert_eq!(rows_in(&world, "recoverable"), ["restartable"]);
}

#[test]
fn the_home_header_leads_with_attns_logo() {
    let world = home(vec![], &[]);

    let header = world.screen().children(Target::key("home.header"));
    let logo = header.first().expect("the home header is empty");
    assert_eq!(logo.role, "image");
    assert_eq!(logo.name.as_deref(), Some("attn"));
}

#[test]
fn home_says_so_when_there_are_no_sessions() {
    let world = home(vec![], &[]);

    assert!(has(&world, "home.empty"));
}

#[test]
fn home_cards_take_their_contents_height_and_the_cards_scroll_together_when_they_outgrow_home() {
    let mut world = home(vec![], &[]);
    let screen = world.screen();
    let home = screen.bounds(Target::key("home")).unwrap();
    let sessions = screen.bounds(Target::key("home.sessions")).unwrap();
    let prs = screen.bounds(Target::key("home.prs")).unwrap();
    assert_eq!(sessions[3], prs[3], "one row of cards, one height");
    assert!(
        sessions[3] == 200.0 && sessions[1] + sessions[3] + 200.0 < home[1] + home[3],
        "an empty card keeps its 200-point floor and leaves the page below it empty: {sessions:?} in {home:?}"
    );

    world.daemon.emit(one_desktop(
        (0..40)
            .map(|n| agent(&format!("s{n}"), "working"))
            .collect(),
    ));
    world.settle();
    let cards = Target::key("home.cards.scroll");
    let last = Target::key("home.session.s39");
    let screen = world.screen();
    let [x, y, w, h] = screen.bounds(cards.clone()).unwrap();
    let hidden = screen.bounds(last.clone()).unwrap();
    assert!(
        hidden[1] > y + h,
        "the 40th agent starts below the fold: {hidden:?}"
    );
    world.gesture(|app| app.runtime.wheel(x + w / 2.0, y + h / 2.0, -4000.0));
    world.settle();
    let screen = world.screen();
    assert!(screen.scrolled(cards).unwrap() > 0.0);
    let shown = screen.bounds(last).unwrap();
    assert!(
        shown[1] + shown[3] <= y + h,
        "scrolling the cards brings the 40th agent into view: {shown:?} in {:?}",
        [x, y, w, h]
    );
}

#[test]
fn an_activity_line_shows_beside_the_name_and_turns_stale_once_it_stops_being_refreshed() {
    let mut world = home(vec![with_activity("s1", 0)], &[]);
    assert_eq!(
        text_of(&world, "home.session.s1.activity"),
        "running the frontend test suite"
    );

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
fn a_stale_activity_reads_its_time_on_the_users_12_hour_clock() {
    let mut world = home(vec![with_activity("s1", 0)], &[]);
    world.use_hour_cycle(attn_app::HourCycle::Twelve);

    world.advance(Duration::from_secs(16 * 60));

    let at = rune::time::LocalTime::at(WALL_START_MS);
    let hour = match at.hour % 12 {
        0 => 12,
        h => h,
    };
    let half = if at.hour < 12 { "AM" } else { "PM" };
    assert_eq!(
        text_of(&world, "home.session.s1.activity"),
        format!(
            "running the frontend test suite, as of {hour}:{:02} {half}",
            at.minute
        )
    );
}

#[test]
fn the_staleness_window_follows_the_configured_cadence() {
    let mut world = home(
        vec![with_activity("s1", 0)],
        &[("activity.intervals", r#"{"watching":1800,"present":1800}"#)],
    );

    world.advance(Duration::from_secs(20 * 60));

    assert_eq!(
        text_of(&world, "home.session.s1.activity"),
        "running the frontend test suite"
    );
}

#[test]
fn a_session_without_activity_shows_no_line() {
    let world = home(vec![agent("s1", "working")], &[]);

    assert!(!has(&world, "home.session.s1.activity"));
}

#[test]
fn in_queue_flow_home_leads_with_the_owed_turns_oldest_first_and_keeps_them_out_of_the_state_groups()
 {
    let world = home(
        vec![
            Session {
                state: "waiting_input".into(),
                ..turn("newer", 10)
            },
            Session {
                state: "pending_approval".into(),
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
fn automation_and_crew_stay_out_of_the_turns_unless_the_crew_joins_the_queue() {
    let automation = AutomationProvenance {
        run_id: "run-1".into(),
        definition_name: "Review with Sol".into(),
        ..AutomationProvenance::default()
    };
    let mut world = home(
        vec![
            Session {
                automations_queue: Some(true),
                automation: Some(automation.clone()),
                ..turn("automation-owed", 60)
            },
            Session {
                automations_queue: Some(true),
                automation: Some(automation),
                ..agent("automation-settled", "working")
            },
            Session {
                crew_member: Some("keel".into()),
                ..turn("crew-owed", 50)
            },
            crew("crew-settled", "marlowe", false),
            turn("ordinary", 40),
        ],
        &[
            ("queue_mode_enabled", "true"),
            ("queue_crew_enabled", "false"),
        ],
    );

    assert_eq!(rows_in(&world, "turns"), ["ordinary"]);
    assert_eq!(rows_in(&world, "waiting"), ["automation-owed", "crew-owed"]);
    assert_eq!(
        rows_in(&world, "working"),
        ["automation-settled", "crew-settled"]
    );

    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(BTreeMap::from([
            ("queue_mode_enabled".to_owned(), "true".to_owned()),
            ("queue_crew_enabled".to_owned(), "true".to_owned()),
        ])),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();

    assert_eq!(rows_in(&world, "turns"), ["crew-owed", "ordinary"]);
    assert_eq!(rows_in(&world, "waiting"), ["automation-owed"]);
}

#[test]
fn all_settled_says_what_is_still_running_once_nothing_is_owed() {
    let world = home(
        vec![
            agent("busy", "working"),
            agent("busy-too", "working"),
            agent("later", "scheduled"),
        ],
        &QUEUE,
    );

    assert_eq!(
        text_of(&world, "home.all-settled.running"),
        "2 working · 1 scheduled"
    );
    assert!(!has(&world, "home.group.turns"));
}

#[test]
fn all_settled_says_nothing_is_running_when_everything_settled_is_parked() {
    let world = home(vec![agent("parked", "idle")], &QUEUE);

    assert_eq!(
        text_of(&world, "home.all-settled.running"),
        "Nothing is running."
    );
}

#[test]
fn the_chief_stays_out_of_the_turns() {
    let world = home(
        vec![Session {
            crew_member: Some("chief-key".into()),
            chief_of_staff: Some(true),
            ..turn("chief", 60)
        }],
        &QUEUE,
    );

    assert!(!has(&world, "home.group.turns"));
    assert!(has(&world, "home.all-settled"));
}

#[test]
fn with_the_queue_off_home_groups_only_by_state() {
    let world = home(vec![turn("asking", 60)], &[]);

    assert!(!has(&world, "home.group.turns"));
    assert!(!has(&world, "home.settled"));
    assert!(!has(&world, "home.all-settled"));
    assert_eq!(rows_in(&world, "waiting"), ["asking"]);
}

#[test]
fn home_reached_by_settling_the_last_turn_follows_the_next_until_switched_off() {
    let mut world = home(vec![turn("s1", 60), agent("s2", "working")], &QUEUE);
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
fn following_is_off_and_still_offered_when_the_user_walked_home() {
    let mut world = home(vec![agent("s1", "working")], &QUEUE);

    assert!(!checked(&world, "home.follow"));

    world.gesture(|app| app.click(Target::key("home.follow")));
    changes(&mut world, turn("s1", 0));
    assert_eq!(sent_ids(&world, "desktop_show_session"), ["s1"]);
}

#[test]
fn following_is_not_offered_while_a_turn_is_owed() {
    let world = home(vec![turn("s1", 60)], &QUEUE);

    assert!(!has(&world, "home.follow"));
}

/// The family each fold caret on Home draws in.
fn caret_families(world: &World) -> Vec<Option<String>> {
    world
        .runtime()
        .elements()
        .into_iter()
        .filter(|e| {
            [attn_ui::glyph::CARET_DOWN, attn_ui::glyph::CARET_RIGHT]
                .contains(&e.text.as_deref().unwrap_or_default())
        })
        .map(|e| e.text_style.and_then(|s| s.family))
        .collect()
}

#[test]
fn a_fold_caret_draws_from_the_symbols_font_the_app_carries() {
    let mut world = home(vec![snoozed("deferred", 60)], &[]);
    let symbols = || [Some("Symbols Nerd Font Mono".to_owned())];
    assert_eq!(caret_families(&world), symbols(), "closed");

    expand_snoozed(&mut world);

    assert_eq!(caret_families(&world), symbols(), "open");
}

#[test]
fn snoozed_agents_sit_in_a_collapsed_group_that_lists_each_wake_time_soonest_first() {
    let mut world = home(
        vec![
            Session {
                state: "idle".into(),
                ..snoozed("back-later", 24 * 60 + 45)
            },
            Session {
                state: "working".into(),
                ..snoozed("back-sooner", 24 * 60)
            },
            agent("running", "working"),
        ],
        &QUEUE,
    );
    assert_eq!(rows_in(&world, "working"), ["running"]);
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

#[test]
fn a_snoozed_agent_unsnoozes_early_with_the_queue_off_too() {
    let mut world = home(vec![snoozed("deferred", 60)], &[]);
    assert!(!has(&world, "home.group.idle"));
    expand_snoozed(&mut world);

    world.gesture(|app| app.click(Target::role("button").name("Unsnooze deferred")));

    assert_eq!(sent_ids(&world, "wake_turn"), ["deferred"]);
    assert!(sent_ids(&world, "desktop_show_session").is_empty());
}

#[test]
fn a_snoozed_chief_is_listed_once_whether_or_not_the_crew_queues() {
    for crew_in_queue in ["true", "false"] {
        let mut world = home(
            vec![Session {
                crew_member: Some("chief-key".into()),
                chief_of_staff: Some(true),
                ..snoozed("chief", 60)
            }],
            &[
                ("queue_mode_enabled", "true"),
                ("queue_crew_enabled", crew_in_queue),
            ],
        );

        expand_snoozed(&mut world);

        assert_eq!(
            rows_in(&world, "snoozed"),
            ["chief"],
            "crew {crew_in_queue}"
        );
    }
}

#[test]
fn a_lapsed_snooze_leaves_the_agent_where_its_state_puts_it() {
    let world = home(
        vec![Session {
            turn_snoozed_until: Some(ago(1)),
            ..agent("unsnoozed", "working")
        }],
        &QUEUE,
    );

    assert!(!has(&world, "home.group.snoozed"));
    assert_eq!(rows_in(&world, "working"), ["unsnoozed"]);
}

#[test]
fn the_settings_button_opens_settings() {
    let mut world = home(vec![], &[]);

    world.gesture(|app| app.click(Target::key("home.settings")));

    assert!(
        world
            .screen()
            .find(Target::role("dialog").name("Settings"))
            .is_some()
    );
}

#[test]
fn at_the_smallest_window_with_every_notice_up_tab_brings_new_whole_into_view() {
    let mut message = one_desktop(vec![agent("busy", "working"), agent("later", "scheduled")]);
    message.settings = Some(BTreeMap::from([
        ("queue_mode_enabled".to_owned(), "true".to_owned()),
        ("uiScale".to_owned(), "1.5".to_owned()),
    ]));
    let mut prefs = rune::prefs::Prefs::memory();
    prefs
        .set(
            attn_app::whats_new::SEEN_PREF,
            &attn_app::whats_new::RELEASE.to_owned(),
        )
        .expect("memory prefs keep every value");
    let mut world =
        World::start_sized_with_prefs(Daemon::scripted().state(message), (800.0, 600.0), prefs);
    world.daemon.emit(attn_protocol::RateLimitedMessage {
        rate_limit_resource: "core".into(),
        rate_limit_reset_at: ago(-5),
        ..attn_protocol::RateLimitedMessage::new()
    });
    world.settle();
    for key in ["home.intro-banner", "home.all-settled", "home.rate-limit"] {
        assert!(has(&world, key), "{key} shows");
    }

    for _ in 0..80 {
        if world.screen().focused().and_then(|n| n.key).as_deref() == Some("home.new") {
            break;
        }
        world.gesture(|app| app.key(super::queue::plain(rune::Key::Tab)));
    }
    let screen = world.screen();
    assert_eq!(
        screen.focused().and_then(|n| n.key).as_deref(),
        Some("home.new"),
        "Tab reaches New"
    );
    let new = screen.bounds(Target::key("home.new")).unwrap();
    let view = screen.bounds(Target::key("home.cards.scroll")).unwrap();
    assert!(
        new[1] >= view[1] - 0.5 && new[1] + new[3] <= view[1] + view[3] + 0.5,
        "New at {new:?} is whole in the view that scrolls it, {view:?}"
    );
}

#[test]
fn shift_tab_back_to_settings_after_wheeling_the_head_away_shows_its_whole_ring() {
    let message = one_desktop(
        (0..40)
            .map(|n| agent(&format!("s{n}"), "working"))
            .collect(),
    );
    let mut world = World::start_sized(Daemon::scripted().state(message), (800.0, 600.0));
    for _ in 0..400 {
        if world.screen().focused().and_then(|n| n.key).as_deref() == Some("home.new") {
            break;
        }
        world.gesture(|app| app.key(super::queue::plain(rune::Key::Tab)));
    }
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("home.new"),
        "Tab reaches New"
    );
    let cards = Target::key("home.cards.scroll");
    let [x, y, w, h] = world.screen().bounds(cards.clone()).unwrap();
    world.gesture(|app| app.runtime.wheel(x + w / 2.0, y + h / 2.0, -4000.0));
    world.settle();
    let settings = world.screen().bounds(Target::key("home.settings")).unwrap();
    assert!(
        settings[1] + settings[3] < y,
        "the wheel takes Settings above the cards: {settings:?}"
    );
    for _ in 0..80 {
        if world.screen().focused().and_then(|n| n.key).as_deref() == Some("home.settings") {
            break;
        }
        world.gesture(|app| {
            app.key(rune::KeyEvent {
                key: rune::Key::Tab,
                mods: rune::Mods {
                    shift: true,
                    ..rune::Mods::default()
                },
            })
        });
    }
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("home.settings"),
        "Tab back reaches Settings"
    );
    super::reach::focus_shows_whole(
        &world,
        "home.cards.scroll",
        super::reach::Ring::Drawn { dark: true },
    )
    .unwrap();
}
