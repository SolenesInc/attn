use attn_app::Action;
use attn_protocol::ProfileID;
use attn_protocol::{
    CalloutAnchorsRequestMessage, CalloutShowRequestMessage, CalloutStep, InitialStateMessage,
};
use attn_testkit::{Target, World};
use rune::Key;
use serde_json::{Value, json};

use super::queue::{from_home, one_desktop, plain};
use super::sidebar::{chord, desktop, pane, session, state};
use super::terminal::{inputs, typed};

const CARD: &str = "callout";
fn start(state: InitialStateMessage) -> World {
    let daemon = super::palette::daemon(state, vec![]);
    daemon.on("callout_result", |_| ());
    World::start(daemon)
}

fn two() -> InitialStateMessage {
    one_desktop(vec![session("first", "idle"), session("second", "idle")])
}

fn two_desktops() -> InitialStateMessage {
    state(
        vec![session("first", "idle"), session("second", "idle")],
        vec![
            desktop("d1", "a", "One", vec![pane("d1", "p1", "first")]),
            desktop("d2", "b", "Two", vec![pane("d2", "p2", "second")]),
        ],
    )
}

fn typing_in_first() -> World {
    let mut both = two_desktops();
    both.desktops.as_mut().unwrap()[0].panes[0].runtime_id = attn_protocol::TerminalID::new("r1");
    let mut world = start(both);
    world.open_desktop();
    world
}

fn step(anchor: &str, text: &str) -> CalloutStep {
    CalloutStep {
        anchor: attn_protocol::CalloutAnchor::from_wire(anchor),
        text: text.into(),
        ..CalloutStep::default()
    }
}

fn agent(session: &str, text: &str) -> CalloutStep {
    CalloutStep {
        session_id: Some(attn_protocol::SessionID::new(session)),
        label: Some(format!("Agent {session}")),
        ..step("agent", text)
    }
}

fn request(id: &str, profile: &str, steps: Vec<CalloutStep>) -> CalloutShowRequestMessage {
    CalloutShowRequestMessage {
        request_id: id.into(),
        profile_id: ProfileID::new(profile),
        from: "Fern".into(),
        steps,
        ..CalloutShowRequestMessage::new()
    }
}

fn last_result(world: &World) -> Value {
    world
        .daemon
        .sent_of("callout_result")
        .pop()
        .expect("the window answered")
}

fn show(world: &mut World, id: &str, steps: Vec<CalloutStep>) -> Value {
    world.daemon.emit(request(id, "work", steps));
    world.settle();
    last_result(world)
}

fn anchors(world: &mut World, id: &str, profile: &str) -> Value {
    world.daemon.emit(CalloutAnchorsRequestMessage {
        request_id: id.into(),
        profile_id: ProfileID::new(profile),
        ..CalloutAnchorsRequestMessage::new()
    });
    world.settle();
    last_result(world)
}

fn answered(id: &str, on_screen: &[&str]) -> Value {
    json!({"cmd": "callout_result", "request_id": id, "on_screen": on_screen})
}

fn refused(id: &str, on_screen: &[&str], missing: &[&str]) -> Value {
    json!({"cmd": "callout_result", "request_id": id, "on_screen": on_screen, "missing": missing})
}

/// What the card says, or nothing when no card shows.
fn card(world: &World) -> Option<String> {
    let screen = world.screen();
    screen.find(Target::key(CARD))?;
    screen
        .find(Target::key("callout.text"))
        .and_then(|n| n.name.or(n.value))
}

fn next_name(world: &World) -> Option<String> {
    world
        .screen()
        .find(Target::key("callout.next"))
        .and_then(|n| n.name)
}

fn key(world: &mut World, key: Key) {
    world.gesture(|app| app.key(plain(key)));
}

fn shows(world: &World, cmd: &str, field: &str) -> Vec<String> {
    world
        .daemon
        .sent_of(cmd)
        .iter()
        .map(|m| m[field].as_str().unwrap_or_default().to_owned())
        .collect()
}

#[test]
fn a_callout_that_arrives_while_you_type_leaves_the_keys_with_the_terminal() {
    let mut world = typing_in_first();
    world.gesture(|app| app.type_text("ab"));

    show(&mut world, "one", vec![agent("second", "Needs you")]);
    assert_eq!(card(&world).as_deref(), Some("Needs you"));
    world.gesture(|app| app.type_text("cd"));
    key(&mut world, Key::Enter);

    show(
        &mut world,
        "two",
        vec![step("garden", "One"), agent("second", "Two")],
    );
    assert_eq!(card(&world).as_deref(), Some("One"));
    world.gesture(|app| app.type_text("e"));
    key(&mut world, Key::Right);
    key(&mut world, Key::Escape);

    assert_eq!(
        inputs(&world),
        ["a", "b", "c", "d", "\r", "e", "\x1b[C", "\x1b"].map(typed)
    );
    assert_eq!(card(&world).as_deref(), Some("One"));
    assert!(world.daemon.sent_of("desktop_show_session").is_empty());

    assert_eq!(next_name(&world).as_deref(), Some("Next"));

    world.gesture(|app| app.key(chord(Action::SessionDetails)));
    assert_eq!(next_name(&world).as_deref(), Some("↵ Next"));
    world.gesture(|app| app.key(chord(Action::SessionDetails)));
    world.gesture(|app| app.type_text("f"));
    assert_eq!(inputs(&world).last(), Some(&typed("f")));

    world.gesture(|app| app.key(chord(Action::SessionDetails)));
    key(&mut world, Key::Enter);
    assert_eq!(card(&world).as_deref(), Some("Two"));
    key(&mut world, Key::Enter);
    assert_eq!(card(&world), None);
    assert_eq!(
        shows(&world, "desktop_show_session", "session_id"),
        ["second"]
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_request_for_another_profile_is_refused_without_naming_anchors_or_replacing_the_card() {
    let mut world = start(from_home(two()));
    let stale = vec![
        step("garden", "Private text"),
        agent("stranger", "Private agent"),
    ];

    world.daemon.emit(request("stale", "other", stale.clone()));
    world.settle();
    assert_eq!(
        last_result(&world),
        refused("stale", &[], &["garden", "agent"])
    );
    assert_eq!(card(&world), None);

    show(&mut world, "keep", vec![step("home", "Keep me")]);
    world.daemon.emit(request("stale-again", "other", stale));
    world.settle();
    assert_eq!(
        last_result(&world),
        refused("stale-again", &[], &["garden", "agent"])
    );
    assert_eq!(
        anchors(&mut world, "stale-anchors", "other"),
        answered("stale-anchors", &[])
    );
    assert_eq!(card(&world).as_deref(), Some("Keep me"));
}
