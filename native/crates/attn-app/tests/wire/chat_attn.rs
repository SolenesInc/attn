use std::time::Duration;

use attn_protocol::{InitialStateMessage, ProfileID, Session};
use attn_testkit::{Daemon, Target, World};
use rune::Key;
use serde_json::{Value, json};

use super::chat_tile::{
    SESSION, change, chat_session, emit, idle, press, shown, start_as, start_with, timeline,
};

const LEAD: &str = "sess-lead";
const RANG: &str = "📬 You have unread items in your attn inbox.\nRun attn inbox to read them.";

fn rang(id: &str, entry: i64, from: Value) -> Value {
    json!({"_tag": "attn", "id": id, "entry": entry, "from": from, "text": RANG, "at": 1_797_920_000_000_i64})
}

fn lead() -> Value {
    json!({"kind": "session", "id": LEAD, "name": "Builder fix-login", "session": LEAD})
}

fn said(world: &World, target: &str) -> String {
    let nodes = world.screen().descendants(Target::key(target.to_owned()));
    let words = nodes.iter().flat_map(|node| [&node.name, &node.value]);
    words.flatten().cloned().collect::<Vec<_>>().join(" ")
}

fn shows(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key.to_owned())).is_some()
}

fn row(id: &str) -> String {
    format!("chat.{SESSION}.{id}")
}

#[test]
fn what_attn_handed_a_chat_is_one_line_that_opens_its_text_and_where_it_came_from() {
    let mut world = start_with(Daemon::scripted(), chat_session(None), |state| {
        let mut sessions = state.sessions.unwrap_or_default();
        sessions.push(Session {
            id: attn_protocol::SessionID::new(LEAD),
            label: "fix-login".into(),
            directory: "/work/a".into(),
            profile_id: ProfileID::new("work"),
            agent: "claude".into(),
            ..Session::default()
        });
        InitialStateMessage {
            sessions: Some(sessions),
            ..state
        }
    });
    world.open_desktop();
    let rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "Fix the bug"},
        {"_tag": "assistant", "id": "a1", "entry": 2, "text": "Fixed it."},
        rang("n1", 4, lead()),
        {"_tag": "assistant", "id": "a2", "entry": 5, "text": "The build is green."},
    ]);
    emit(&mut world, 1, true, timeline(rows, idle()));
    let line = row("n1");

    assert_eq!(shown(&world), ["u1", "a1", "n1", "a2"]);
    let closed = said(&world, &line);
    assert!(closed.contains("From Builder fix-login"), "{closed}");
    assert!(closed.contains(':'), "the line tells the time: {closed}");
    assert!(!closed.contains("unread items"), "{closed}");
    assert!(world.runtime_is_at_rest(), "an idle chat draws nothing");

    press(&mut world, Key::Escape);
    world.gesture(|app| app.click(Target::key(line.clone())));
    world.settle();
    assert!(said(&world, &line).contains("unread items"));
    press(&mut world, Key::Enter);
    assert!(!said(&world, &line).contains("unread items"));
    press(&mut world, Key::Enter);
    assert!(said(&world, &line).contains("unread items"));
    assert!(world.runtime_is_at_rest(), "an open line draws nothing");

    world.gesture(|app| app.click(Target::key("tile.c.chat.source.n1")));
    world.settle();
    let asked = world.daemon.sent_of("desktop_show_session");
    assert_eq!(asked.len(), 1, "the press shows the agent");
    assert_eq!(asked[0]["session_id"], LEAD);
}

#[test]
fn a_line_names_a_routine_a_seed_or_an_ask_and_attn_itself_has_nothing_to_open() {
    let mut world = start_as(Daemon::scripted(), chat_session(None));
    let rows = json!([
        rang(
            "n1",
            1,
            json!({"kind": "automation", "id": "r1", "name": "Morning check-in", "session": LEAD})
        ),
        rang(
            "n2",
            2,
            json!({"kind": "seed", "id": "s-1", "name": "Fix the login"})
        ),
        rang(
            "n3",
            3,
            json!({"kind": "ask", "id": "a-1", "name": "Which color?"})
        ),
        rang("n4", 4, json!({"kind": "attn", "name": "attn"})),
    ]);
    emit(&mut world, 1, true, timeline(rows, idle()));

    for (id, from, source) in [
        ("n1", "From the routine Morning check-in", Some("Open run")),
        ("n2", "From the seed Fix the login", Some("Open seed")),
        ("n3", "From the ask Which color?", None),
        ("n4", "From attn", None),
    ] {
        let line = said(&world, &row(id));
        assert!(line.contains(from), "{id}: {line}");
        let press = world
            .screen()
            .find(Target::key(format!("tile.c.chat.source.{id}")))
            .and_then(|node| node.name);
        assert_eq!(press.as_deref(), source, "{id}");
    }
}

#[test]
fn a_run_that_has_said_nothing_shows_nothing_until_a_call_waits_or_it_speaks() {
    let mut world = start_as(Daemon::scripted(), chat_session(None));
    let rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "Fix the bug"},
        {"_tag": "assistant", "id": "a1", "entry": 2, "text": "Fixed it."},
    ]);
    emit(&mut world, 1, true, timeline(rows, idle()));
    let before = said(&world, "tile.c");

    let working = json!([
        ["s", ["state", "status"], "working"],
        ["s", ["state", "since"], 0],
        ["s", ["state", "silent"], true],
    ]);
    change(&mut world, 2, working);
    assert_eq!(said(&world, "tile.c"), before);
    assert!(!shows(&world, "tile.c.chat.status"));
    assert!(!shows(&world, "tile.c.chat.stop"));
    assert!(
        world.runtime_rests_for(Duration::from_secs(2)),
        "a run that shows nothing counts no seconds"
    );

    let asks = json!({"_tag": "call", "id": "c1", "entry": 5, "kind": "execute", "name": "Bash",
        "status": "running", "subject": "git push", "approval": {"state": "waiting"}});
    change(&mut world, 3, json!([["p", ["rows"], 2, 0, [asks]]]));
    assert!(said(&world, "tile.c").contains("Needs your OK"));
    assert!(shows(&world, "tile.c.chat.stop"));

    change(&mut world, 4, json!([["p", ["rows"], 2, 1, []]]));
    assert!(!shows(&world, "tile.c.chat.status"));

    let speaks = json!([
        ["d", ["state", "silent"]],
        ["p", ["rows"], 2, 0, [
            rang("n1", 4, lead()),
            {"_tag": "assistant", "id": "a2", "entry": 6, "text": "The build is red.", "streaming": true},
        ]],
    ]);
    change(&mut world, 5, speaks);
    assert_eq!(shown(&world), ["u1", "a1", "n1", "a2"]);
    assert!(said(&world, "tile.c").contains("Working for"));
    assert!(shows(&world, "tile.c.chat.stop"));
}

#[test]
fn what_waits_from_attn_says_where_it_came_from_and_not_the_text_the_agent_gets() {
    let mut world = start_as(Daemon::scripted(), chat_session(None));
    let state = json!({"status": "working", "since": 1, "inbox": [
        {"input": "i1", "text": RANG, "steer": false, "from": lead()},
        {"input": "i2", "text": "then run clippy", "steer": false},
    ]});
    emit(&mut world, 1, true, timeline(json!([]), state));

    assert_eq!(
        said(&world, "tile.c.chat.queue_tray.0"),
        "Queued From Builder fix-login"
    );
    assert_eq!(
        said(&world, "tile.c.chat.queue_tray.1"),
        "Queued then run clippy"
    );
}
