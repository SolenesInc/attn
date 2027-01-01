//! Crew members in the sidebar: every member of the profile in the queue's crew block, a start
//! that takes two clicks for a member between sessions, and Ask to close for a member in one.

use attn_protocol::CrewCloseResultMessage;
use std::time::Duration;

use attn_protocol::{CrewMember, CrewStartResultMessage, InitialStateMessage, ProfileID, Session};
use attn_testkit::{Daemon, Request, Target, World, message};
use rune::{Key, KeyEvent, Mods, Pixels};
use serde_json::{Value, json};

use super::queue::{crew, from_home, one_desktop, queue};
use super::sidebar::session;

fn member(id: &str) -> CrewMember {
    let mut name = id.to_owned();
    name[..1].make_ascii_uppercase();
    CrewMember {
        id: id.into(),
        name,
        profile_id: ProfileID::new("work"),
        revision: 1,
        resolved_agent: "claude".into(),
        ..CrewMember::default()
    }
}

fn roster() -> Vec<CrewMember> {
    vec![member("alder"), member("keel"), member("trellis")]
}

fn keel_day() -> Session {
    crew("sess-keel", "keel", false)
}

fn in_queue(sessions: Vec<Session>, crew: Vec<CrewMember>) -> InitialStateMessage {
    InitialStateMessage {
        crew: Some(crew),
        ..queue(one_desktop(sessions))
    }
}

fn start(state: InitialStateMessage) -> World {
    let mut world = World::start(Daemon::scripted().state(state));
    world.settle();
    world
}

fn starting(world: &World) {
    world.daemon.on("crew_start", |r: &Request| {
        let member = r["member"].as_str().unwrap_or_default();
        let member = member.strip_prefix("member:").unwrap_or(member).to_owned();
        message(CrewStartResultMessage {
            success: true,
            session_id: Some(attn_protocol::SessionID::new(format!("sess-{member}"))),
            member: Some(member),
            ..CrewStartResultMessage::new()
        })
    });
}

fn click(world: &mut World, key: &str) {
    world
        .automate("press", json!({"target": {"key": key}}))
        .unwrap_or_else(|why| panic!("press {key}: {why}"));
}

fn press(world: &mut World, key: Key) {
    world.gesture(|app| {
        app.key(KeyEvent {
            key,
            mods: Mods::default(),
        })
    });
}

/// Puts the pointer over the row keyed `key`, which shows its buttons.
pub(super) fn hover(world: &mut World, key: &str) {
    let [x, y, w, h] = world
        .screen()
        .bounds(Target::key(key))
        .unwrap_or_else(|| panic!("{key} is on screen"));
    world.gesture(|app| app.move_to((x + w / 2.0, y + h / 2.0)));
}

fn row(member: &str) -> String {
    format!("sidebar.crew.{member}")
}

fn sun(member: &str) -> String {
    format!("{}.start", row(member))
}

fn named(world: &World, key: &str) -> Option<String> {
    world.screen().find(Target::key(key)).and_then(|n| n.name)
}

fn shows(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

fn armed(world: &World, member: &str) -> bool {
    world
        .screen()
        .get(Target::key(row(member)))
        .value
        .as_deref()
        == Some("armed")
}

fn starts(world: &World) -> Vec<Value> {
    world
        .daemon
        .sent_of("crew_start")
        .iter()
        .map(|r| r["member"].clone())
        .collect()
}

#[test]
fn with_the_queue_off_the_crew_pill_bar_shows_every_member_above_the_desktops() {
    let chief_day = crew("sess-chief", "chief", true);
    let mut state = one_desktop(vec![chief_day, keel_day()]);
    state.crew = Some(vec![
        CrewMember {
            chief: Some(true),
            agent: Some("claude".into()),
            binding_session: Some(attn_protocol::SessionID::new("sess-chief")),
            ..member("chief")
        },
        member("alder"),
        CrewMember {
            binding_session: Some(attn_protocol::SessionID::new("sess-keel")),
            ..member("keel")
        },
    ]);
    let mut world = start(state);
    starting(&world);
    assert!(shows(&world, "sidebar.crew.chief"));
    assert!(shows(&world, "sidebar.crew.alder"));
    assert!(shows(&world, "sidebar.crew.keel"));

    click(&mut world, "sidebar.crew.alder");
    assert!(starts(&world).is_empty());
    assert_eq!(
        world
            .screen()
            .get(Target::key("sidebar.crew.alder"))
            .value
            .as_deref(),
        Some("armed")
    );
    assert!(shows(&world, "sidebar.crew.alder.confirm"));
    press(&mut world, Key::Escape);
    assert_eq!(
        world
            .screen()
            .get(Target::key("sidebar.crew.alder"))
            .value
            .as_deref(),
        Some("between sessions")
    );
    world.advance(Duration::from_secs(4));
    assert!(world.runtime_is_at_rest());

    click(&mut world, "sidebar.crew.alder");
    click(&mut world, "sidebar.crew.alder.start");
    assert_eq!(starts(&world), [json!("member:alder")]);

    click(&mut world, "sidebar.crew.keel");
    assert_eq!(
        world.daemon.sent_of("desktop_show_session").last().unwrap()["session_id"],
        "sess-keel"
    );
    click(&mut world, "sidebar.crew.keel.actions");
    click(&mut world, "session.menu.ask-close");
    assert_eq!(
        world.daemon.sent_of("crew_close")[0]["member"],
        "member:keel"
    );

    click(&mut world, "sidebar.crew.chief.actions");
    click(&mut world, "session.menu.route");
    assert!(shows(&world, "chief-setup"));
    press(&mut world, Key::Escape);
    assert!(!shows(&world, "chief-setup"));
    assert_eq!(
        focused(&world).as_deref(),
        Some("sidebar.crew.chief"),
        "closing Chief setup in desktop flow returns focus to Chief's pill"
    );

    world.daemon.on("crew_close", |_| ());
    click(&mut world, "sidebar.crew.chief.actions");
    click(&mut world, "session.menu.ask-close");
    assert_eq!(
        world.daemon.sent_of("crew_close").last().unwrap()["member"],
        "member:chief"
    );
    assert!(shows(&world, "sidebar.crew.chief.closing"));

    click(&mut world, "sidebar.rule.crew.manage");
    assert!(shows(&world, "crew.page"));
}

#[test]
fn starting_takes_a_second_click_that_says_so_and_shows_the_session_the_daemon_names() {
    let mut world = start(in_queue(vec![session("s1", "idle")], roster()));
    starting(&world);
    click(&mut world, &sun("trellis"));
    assert!(starts(&world).is_empty());
    assert!(armed(&world, "trellis"));
    assert_eq!(
        named(&world, &sun("trellis")).as_deref(),
        Some("Start Trellis — click again to confirm")
    );
    assert!(shows(&world, &format!("{}.confirm", row("trellis"))));
    let armed_sun = world.screen().get(Target::key(sun("trellis")));
    assert!(
        !armed_sun.is("expanded") && !armed_sun.is("collapsed"),
        "the armed start opens nothing, yet says {:?}",
        armed_sun.states
    );
    click(&mut world, &sun("trellis"));
    assert_eq!(starts(&world), [json!("member:trellis")]);
    let shown = world.daemon.sent_of("desktop_show_session");
    assert_eq!(shown.last().unwrap()["session_id"], "sess-trellis");
}

fn focused(world: &World) -> Option<String> {
    world.screen().focused().and_then(|n| n.key)
}

fn tab_to(world: &mut World, key: &str) {
    let mut seen = Vec::new();
    while focused(world).as_deref() != Some(key) {
        let at = focused(world);
        assert!(
            !seen.contains(&at),
            "Tab never reaches {key}; it went {seen:?}"
        );
        seen.push(at);
        press(world, Key::Tab);
    }
}

fn space() -> Key {
    Key::Text(" ".into())
}

#[test]
fn a_keyboard_user_arms_a_start_on_it_and_confirms_or_stands_it_down_there() {
    let start_key = sun("trellis");
    let mut world = start(in_queue(vec![session("s1", "idle")], roster()));
    starting(&world);
    tab_to(&mut world, &start_key);
    press(&mut world, space());
    assert!(armed(&world, "trellis"), "Space arms the start");
    assert!(starts(&world).is_empty());
    assert_eq!(
        focused(&world).as_deref(),
        Some(start_key.as_str()),
        "arming keeps the focus on the start"
    );
    press(&mut world, space());
    assert_eq!(starts(&world), [json!("member:trellis")]);

    let mut world = start(in_queue(vec![session("s1", "idle")], roster()));
    starting(&world);
    tab_to(&mut world, &start_key);
    press(&mut world, space());
    assert!(armed(&world, "trellis"));
    press(&mut world, Key::Escape);
    assert!(!armed(&world, "trellis"), "Escape stands the start down");
    assert_eq!(focused(&world).as_deref(), Some(start_key.as_str()));
    assert!(starts(&world).is_empty());
}

#[test]
fn ask_to_close_asks_the_member_in_session_and_a_refusal_says_why() {
    let mut world = start(in_queue(vec![session("s1", "idle"), keel_day()], roster()));
    world.daemon.answer_in_turn(
        "crew_close",
        [
            attn_testkit::Answer::Reply(message(CrewCloseResultMessage {
                success: true,
                ..CrewCloseResultMessage::new()
            })),
            attn_testkit::Answer::Reply(message(CrewCloseResultMessage {
                success: false,
                error: Some("session sess-keel cannot receive agent messages".into()),
                ..CrewCloseResultMessage::new()
            })),
        ],
    );
    click(&mut world, "sidebar.crew.keel.actions");
    assert_eq!(
        named(&world, "session.menu.ask-close").as_deref(),
        Some("Ask Keel to close")
    );
    click(&mut world, "session.menu.ask-close");
    assert_eq!(
        world.daemon.sent_of("crew_close")[0]["member"],
        "member:keel"
    );
    assert_eq!(notice(&world), None);
    click(&mut world, "sidebar.crew.keel.actions");
    click(&mut world, "session.menu.ask-close");
    assert_eq!(
        notice(&world).as_deref(),
        Some("session sess-keel cannot receive agent messages")
    );
}

fn notice(world: &World) -> Option<String> {
    named(world, "notice.text")
}

#[test]
fn a_member_in_session_shows_its_own_icon_in_place_of_its_harness_mark() {
    let mut state = one_desktop(vec![
        crew("sess-keel", "keel", false),
        crew("sess-trellis", "trellis", false),
    ]);
    state.crew = Some(vec![
        CrewMember {
            binding_session: Some(attn_protocol::SessionID::new("sess-keel")),
            icon: Some("spark".into()),
            name: "Twin".into(),
            ..member("keel")
        },
        CrewMember {
            binding_session: Some(attn_protocol::SessionID::new("sess-trellis")),
            name: "Twin".into(),
            ..member("trellis")
        },
    ]);
    let world = start(from_home(state));
    let width = |member: &str| world.screen().bounds(Target::key(row(member))).unwrap()[2];
    assert!(shows(&world, &format!("{}.state", row("keel"))));
    assert_eq!(width("keel"), width("trellis"));
}

fn red_extent(pixels: &Pixels) -> Option<(u32, u32)> {
    let (width, _) = pixels.size();
    let rgba = pixels.rgba();
    let red: Vec<(u32, u32)> = (0..)
        .zip(rgba.as_chunks::<4>().0)
        .filter(|(_, [r, g, b, a])| *r > 128 && *g < 64 && *b < 64 && *a > 128)
        .map(|(at, _)| (at % width, at / width))
        .collect();
    let span = |along: fn(&(u32, u32)) -> u32| {
        Some(red.iter().map(along).max()? - red.iter().map(along).min()? + 1)
    };
    Some((span(|at| at.0)?, span(|at| at.1)?))
}

#[test]
fn a_member_drawing_keeps_its_shape_when_its_viewbox_is_not_square() {
    let drawing = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 24"><circle cx="24" cy="12" r="12" fill="#ff0000"/></svg>"##;
    let keel = CrewMember {
        icon_svg: Some(drawing.into()),
        ..member("keel")
    };
    let mut world = start(in_queue(vec![session("s1", "idle")], vec![keel]));

    let pixels = world.pixels_when(&sun("keel"), |drawn| red_extent(drawn).is_some());

    let (width, height) = red_extent(&pixels).expect("keel's circle is drawn");
    assert!(
        width.abs_diff(height) <= 1,
        "keel's circle is drawn {width} by {height} pixels"
    );
}
