//! 1,000 sessions on 9 desktops, with every field of `protocol.Session` filled as real sessions fill
//! them, and 200 chats of 50 messages, as module data and the changes the measured cases make.

use std::collections::BTreeMap;

use attn_protocol::Session;
use rune_luau::Data;
use serde_json::{Value, json};

use crate::store::{Change, Path, path};

pub const NOW: &str = "2026-12-18T23:00:00Z";
pub const SESSIONS: usize = 1_000;
pub const DESKTOPS: usize = 9;
pub const CHATS: usize = 200;
pub const MESSAGES: usize = 50;
pub const OPEN_CHAT: usize = 0;

const STATES: [&str; 6] = [
    "working",
    "waiting_input",
    "idle",
    "needs_approval",
    "working",
    "launching",
];
const AGENTS: [&str; 5] = ["alpha1", "beta2", "shell", "alpha1", "beta2"];
const ROLES: [&str; 4] = ["builder", "orchestrator", "pathfinder", "prototyper"];
const ROLE_GROUPS: [&str; 7] = [
    "crew",
    "orchestrators",
    "builders",
    "pathfinders",
    "prototypers",
    "other-roles",
    "sessions",
];
/// Tiles on the desktop in view: six agents side by side.
const TILES: usize = 6;

pub fn session_id(i: usize) -> String {
    format!(
        "{:08x}-4c1e-4a2b-9f3d-{i:012x}",
        (i as u64).wrapping_mul(2_654_435_761) as u32
    )
}

fn desktop_id(d: usize) -> String {
    format!("profile-00000000/desktop_{}", d + 1)
}

fn minutes_before(minutes: usize) -> String {
    clock(-(minutes as i64) * 60)
}

fn minutes_after(minutes: usize) -> String {
    clock(minutes as i64 * 60)
}

fn clock(offset_s: i64) -> String {
    let t = crate::timing::epoch(NOW) + offset_s;
    let (days, secs) = (t.div_euclid(86_400), t.rem_euclid(86_400));
    let (y, m, d) = civil(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:06}Z",
        secs / 3600,
        secs / 60 % 60,
        secs % 60,
        (t * 7919).rem_euclid(1_000_000)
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

pub fn placed(i: usize) -> Option<(usize, usize)> {
    (i < 900).then_some((i % DESKTOPS, i / DESKTOPS))
}

fn seed_id(i: usize) -> Option<String> {
    (!i.is_multiple_of(3)).then(|| format!("s-{:06x}", i * 7919 % 0xff_ffff))
}

fn parent(i: usize) -> Option<usize> {
    match i % 8 {
        1 if i >= DESKTOPS => Some(i - DESKTOPS),
        5 => Some(i - 1),
        _ => None,
    }
}

fn host(i: usize) -> Option<&'static str> {
    match i % 10 {
        8 => Some("attn-linux"),
        9 => Some("ai-sandbox"),
        _ => None,
    }
}

fn delegation_role(i: usize) -> Value {
    match i % (ROLES.len() + 2) {
        4 => json!({ "icon": "diamond", "name": "Release captain" }),
        5 => Value::Null,
        r => {
            let role = ROLES[r];
            json!({ "builtin": role, "icon": "hammer", "name": format!("{}{}", role[..1].to_uppercase(), &role[1..]) })
        }
    }
}

/// Session `i` in its `version`th state: each version moves its state and its turn.
pub fn session(i: usize, version: usize) -> Session {
    let id = session_id(i);
    let repo = ["attn", "rune", "victor-cloud", "oven", "shell-config"][i % 5];
    let directory = format!("/Users/victor/projects/victor/{repo}--task-{i}");
    let state = STATES[(i + version) % STATES.len()];
    let owed = (i + version).is_multiple_of(7);
    let snoozed = i.is_multiple_of(11);
    let crew = i % 80 == 3;
    let model = if AGENTS[i % 5] == "beta2" {
        "model-b-large"
    } else {
        "model-a-largest"
    };
    let attention = json!({
        "at": minutes_before(i % 40),
        "decider": "brout",
        "fallback": "rules",
        "fallback_reason": "model timed out",
        "label": "Needs a decision",
        "reason": "The agent asked which branch to land on",
        "verdict": if owed { "wanted" } else { "not_wanted" },
    });
    let launch = json!({
        "cwd": directory,
        "made_worktree": directory,
        "repository": format!("/Users/victor/projects/victor/{repo}"),
        "steps": [
            { "finished_at": minutes_before(i % 60 + 3), "kind": "worktree", "label": "Make the worktree", "started_at": minutes_before(i % 60 + 4), "state": "done" },
            { "finished_at": minutes_before(i % 60 + 2), "kind": "setup", "label": "Run the setup script", "started_at": minutes_before(i % 60 + 3), "state": "done" },
            { "kind": "agent", "label": "Start the agent", "started_at": minutes_before(i % 60 + 2), "state": "running" },
        ],
        "worktree": { "branch": format!("task-{i}"), "existing": false, "starting_from": "main" },
    });
    let usage = json!({
        "cost_usd": i as f64 * 0.013 + version as f64 * 0.002,
        "has_unpriced_usage": false,
        "models": [{
            "cache_read_tokens": 10_042_048 + i * 31 + version,
            "cache_write_1h_tokens": 355_845,
            "cache_write_5m_tokens": 0,
            "cache_write_unclassified_tokens": 0,
            "cost_usd": i as f64 * 0.013,
            "has_unpriced_usage": false,
            "input_tokens": 134,
            "model": model,
            "output_tokens": 74_714 + version,
            "purpose": "agent",
            "total_tokens": 10_472_741 + i * 31 + version,
        }],
        "total_tokens": 10_472_741 + i * 31 + version,
    });
    let mut v = json!({
        "activity": format!("Working through step {} of the plan for task {i}", version % 9 + 1),
        "activity_at": minutes_before(i % 50 + version % 3),
        "agent": AGENTS[i % 5],
        "attention": attention,
        "auto_settle_dismiss_armed": i.is_multiple_of(9),
        "auto_settle_fires_at": minutes_after(i % 5 + 1),
        "auto_settle_held": i.is_multiple_of(17),
        "branch": format!("task-{i}"),
        "command_terminal": i % 50 == 7,
        "context_window_cap": 1_000_000,
        "conversation_started": true,
        "delegated_from_chief": i.is_multiple_of(6),
        "delegation_role": delegation_role(i),
        "directory": directory,
        "id": id,
        "is_worktree": true,
        "kind": "terminal",
        "label": if i.is_multiple_of(3) { String::new() } else { format!("Task {i}: measure module code") },
        "last_model_request_at": minutes_before(i % 30),
        "last_seen": minutes_before(i % 20),
        "launch": launch,
        "main_repo": format!("/Users/victor/projects/victor/{repo}"),
        "profile_id": "profile-00000000-0000-4000-8000-000000000000",
        "push_bell": { "level": "turns", "until": minutes_after(120) },
        "repository": format!("/Users/victor/projects/victor/{repo}"),
        "repository_origin": format!("github.com/solenesinc/{repo}"),
        "seed_id": seed_id(i),
        "state": state,
        "state_reason": "program_working",
        "state_since": minutes_before(i % 90 + version % 5),
        "state_updated_at": minutes_before(version % 5),
        "terminal_build_stale": false,
        "title": format!("Measure module code at 1,000 sessions, part {i}"),
        "turn_by_agent": owed,
        "turn_opened_at": if owed { json!(minutes_before(i % 240 + version % 11)) } else { Value::Null },
        "turn_owed": owed,
        "turn_snoozed_until": if snoozed { json!(if i.is_multiple_of(22) { minutes_before(30) } else { minutes_after(i % 600 + 10) }) } else { Value::Null },
        "usage": usage,
    });
    let o = v.as_object_mut().expect("a session is an object");
    if let Some(p) = parent(i) {
        o.insert("parent_session_id".into(), json!(session_id(p)));
        o.insert("dispatcher_session_id".into(), json!(session_id(p)));
        o.insert(
            "dispatcher".into(),
            json!({ "name": format!("Task {p}"), "ref": format!("session:{}", session_id(p)) }),
        );
        o.insert(
            "delegates_to".into(),
            json!({ "routing": "seed", "set_on": session_id(p) }),
        );
    }
    if let Some(h) = host(i) {
        o.insert("host".into(), json!(h));
    }
    if (900..960).contains(&i) {
        o.insert("hidden".into(), json!(true));
    }
    if i.is_multiple_of(66) {
        o.insert("priority".into(), json!(true));
    }
    if crew {
        o.insert("crew_member".into(), json!(format!("crew-{}", i / 80)));
        o.insert("crew_member_name".into(), json!(format!("Crew {}", i / 80)));
        o.insert("chief_of_staff".into(), json!(i == 3));
    }
    if i % 20 == 13 {
        o.insert("automations_queue".into(), json!(true));
        o.insert("automation".into(), json!({
            "definition_id": i / 20,
            "definition_name": "Review main",
            "pull_request": { "head_sha": format!("{:040x}", i), "number": i, "repository": "solenesinc/attn", "title": "Land it", "url": format!("https://github.com/solenesinc/attn/pull/{i}") },
            "run_id": format!("run-{i}"),
            "superseded": false,
            "trigger_type": "schedule",
        }));
    }
    if i.is_multiple_of(5) {
        o.insert("pull_requests".into(), json!([{
            "ci_status": "success", "created_at": minutes_before(600), "mergeable_state": "clean", "number": 4000 + i,
            "readiness_reason": "checks pass", "readiness_state": "ready", "repository": format!("solenesinc/{repo}"),
            "review_status": "approved", "settling_until": minutes_after(3), "state": "open", "status_fetched_at": minutes_before(1),
            "title": format!("Task {i}"), "url": format!("https://github.com/solenesinc/{repo}/pull/{}", 4000 + i),
            "watch_error": "", "watch_health": "ok", "watch_last_checked_at": minutes_before(1), "watch_mode": "beta2",
            "watch_reviewer": "beta2", "watching": true,
        }]));
    }
    if i.is_multiple_of(25) {
        o.insert("closed_dispatchers".into(), json!([{
            "delegation_role": { "builtin": "orchestrator", "name": "Orchestrator" },
            "dispatcher": { "name": "Old orchestrator", "ref": "session:old" },
            "dispatcher_session_id": "old",
            "entry": { "agent": "alpha1", "closed_at": minutes_before(300), "directory": directory, "id": "old", "kind": "terminal", "label": "Old orchestrator", "last_seen": minutes_before(300), "profile_id": "profile-00000000-0000-4000-8000-000000000000", "profile_name": "Default", "state": "idle" },
        }]));
        o.insert(
            "conversation_shared_with".into(),
            json!([session_id(i + 1)]),
        );
        o.insert("fork_offer".into(), json!(session_id(i + 2)));
        o.insert("succeeds".into(), json!(session_id(i + 3)));
        o.insert(
            "terminal_exit".into(),
            json!({ "at": minutes_before(2), "code": 0, "signal": "" }),
        );
    }
    serde_json::from_value(v).expect("the fixture is a protocol.Session")
}

pub fn data(value: Value) -> Data {
    match value {
        Value::Null => Data::Nil,
        Value::Bool(b) => Data::Bool(b),
        Value::Number(n) => match n.as_i64() {
            Some(i) => Data::Integer(i),
            None => Data::Number(n.as_f64().unwrap_or(0.0)),
        },
        Value::String(s) => Data::String(s),
        Value::Array(items) => Data::List(items.into_iter().map(data).collect()),
        Value::Object(fields) => Data::Map(fields.into_iter().map(|(k, v)| (k, data(v))).collect()),
    }
}

fn session_data(i: usize, version: usize) -> Data {
    data(serde_json::to_value(session(i, version)).expect("a session serializes"))
}

fn map(fields: impl IntoIterator<Item = (&'static str, Data)>) -> Data {
    Data::Map(
        fields
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect::<BTreeMap<_, _>>(),
    )
}

/// Everything the timing child's sessions screen reads, as attn's module feed would put it, one
/// item at a time.
pub fn sessions_load() -> Vec<Change> {
    load(map([
        ("queue_mode_enabled", Data::Bool(true)),
        ("queue_crew_enabled", Data::Bool(false)),
        ("queue_show_hidden_sessions", Data::Bool(true)),
    ]))
}

/// Everything the shipped Sessions screen reads on a desktop with every agent listed: settings as
/// attn feeds them, as strings, the app, the harnesses attn knows, the keys of the actions its
/// heads name, and the tiles in view.
pub fn shipped_load() -> Vec<Change> {
    let on = |on: bool| Data::String(on.to_string());
    let mut changes = load(map([
        ("queue_mode_enabled", on(true)),
        ("queue_crew_enabled", on(false)),
        ("queue_show_hidden_sessions", on(true)),
        ("sidebar_harness_logos_enabled", on(true)),
    ]));
    for (id, name) in [("alpha1", "Alpha"), ("beta2", "Beta"), ("shell", "Shell")] {
        changes.push(Change::put(
            path(&["attn", "harnesses", id]),
            map([("name", Data::String(name.into()))]),
        ));
    }
    for (action, keys) in [("session.jumpToWaiting", "⌘J"), ("session.nextRun", "⌘⇧J")] {
        changes.push(Change::put(
            path(&["attn", "keys", action]),
            Data::String(keys.into()),
        ));
    }
    changes.push(Change::put(
        path(&["attn", "app", "name"]),
        Data::String("attn".into()),
    ));
    changes.push(Change::put(
        path(&["sessions", "lists", "sessions", "agents"]),
        Data::Bool(true),
    ));
    let tiles =
        (0..SESSIONS).filter(|i| placed(*i).is_some_and(|(d, order)| d == 0 && order < TILES));
    for (at, i) in tiles.enumerate() {
        changes.push(Change::put(
            vec!["attn".into(), "shown".into(), session_id(i)],
            map([("active", Data::Bool(at == 0))]),
        ));
    }
    changes
}

fn load(settings: Data) -> Vec<Change> {
    let mut changes = vec![Change::put(path(&["attn", "settings"]), settings)];
    for (name, reachable) in [("local", true), ("ai-sandbox", true), ("attn-linux", false)] {
        changes.push(Change::put(
            path(&["attn", "machines", name]),
            map([("reachable", Data::Bool(reachable))]),
        ));
    }
    for d in 0..DESKTOPS {
        changes.push(Change::put(
            vec!["attn".into(), "desktops".into(), desktop_id(d)],
            map([
                ("order_key", Data::String(format!("a{d}"))),
                ("slot", Data::Integer(d as i64 + 1)),
                ("name", Data::String(format!("Desktop {}", d + 1))),
                ("id", Data::String(desktop_id(d))),
                ("home", Data::Bool(false)),
                ("current", Data::Bool(d == 0)),
                ("listed", Data::Bool(true)),
            ]),
        ));
    }
    for i in 0..SESSIONS {
        let id = session_id(i);
        if let Some((d, order)) = placed(i) {
            changes.push(Change::put(
                vec!["attn".into(), "placements".into(), id.clone()],
                map([
                    ("desktop", Data::String(desktop_id(d))),
                    ("order", Data::Integer(order as i64)),
                ]),
            ));
        }
        if i % 13 == 0 {
            changes.push(Change::put(
                vec!["attn".into(), "open_asks".into(), id.clone()],
                map([("open", Data::Integer((i % 3 + 1) as i64))]),
            ));
        }
        if let Some(seed) = seed_id(i) {
            changes.push(Change::put(
                vec!["attn".into(), "seeds".into(), seed.clone()],
                map([
                    ("id", Data::String(seed)),
                    (
                        "title",
                        Data::String(format!("Measure module code, part {i}")),
                    ),
                    (
                        "step_slug",
                        Data::String(format!("measure-module-code-part-{i}")),
                    ),
                    ("status", Data::String("growing".into())),
                ]),
            ));
        }
        changes.push(Change::put(
            vec!["attn".into(), "sessions".into(), id],
            session_data(i, 0),
        ));
    }
    changes
}

pub fn sessions_list() -> Path {
    path(&["attn", "sessions"])
}

/// The `rep`th case-1 change: one session's state and turn move, sent whole as
/// `session_state_changed` sends it.
pub fn session_change(rep: usize) -> (String, Change) {
    let i = rep * 7_919 % SESSIONS;
    let id = session_id(i);
    (
        id.clone(),
        Change::put(
            vec!["attn".into(), "sessions".into(), id],
            session_data(i, rep / SESSIONS + 1 + rep % 13),
        ),
    )
}

pub fn every_item_reads(rep: usize) -> Change {
    Change::put(
        path(&["attn", "settings", "queue_crew_enabled"]),
        Data::Bool(rep.is_multiple_of(2)),
    )
}

/// The `rep`th case-2 change of the shipped list: choosing every role in its view and clearing
/// the choice again, which every item's order reads.
pub fn view_roles(rep: usize) -> Change {
    let roles = path(&["sessions", "view", "roles"]);
    if rep.is_multiple_of(2) {
        Change::put(roles, map(ROLE_GROUPS.map(|role| (role, Data::Bool(true)))))
    } else {
        Change::remove(roles)
    }
}

/// The `rep`th keystroke in the shipped list's filter: the person types "task 77" a letter at a
/// time, and clears it.
pub fn filter_key(rep: usize) -> Change {
    const TYPED: &str = "task 77";
    let text = path(&["sessions", "filter", "sessions", "text"]);
    match rep % (TYPED.len() + 1) {
        at if at < TYPED.len() => Change::put(text, Data::String(TYPED[..=at].into())),
        _ => Change::remove(text),
    }
}

fn chat_id(c: usize) -> String {
    format!("chat-{c:04}")
}

fn message_id(c: usize, m: usize) -> String {
    format!("m-{c:04}-{m:08}")
}

fn message(c: usize, m: usize, at_s: i64) -> (String, Data) {
    let id = message_id(c, m);
    let fields = map([
        ("id", Data::String(id.clone())),
        (
            "from",
            Data::String(["Ana", "Bo", "Victor", "Kim"][m % 4].to_owned()),
        ),
        (
            "text",
            Data::String(format!(
                "Message {m} in chat {c}: are we still on for the review this afternoon?"
            )),
        ),
        ("at", Data::String(clock(at_s))),
        ("read", Data::Bool(m + 3 < MESSAGES)),
    ]);
    (id, fields)
}

pub fn chats_list() -> Path {
    path(&["glance", "chats"])
}

pub fn messages_list(c: usize) -> Path {
    vec![
        "glance".into(),
        "chats".into(),
        chat_id(c),
        "messages".into(),
    ]
}

pub fn chats_load() -> Vec<Change> {
    (0..CHATS)
        .map(|c| {
            let messages = (0..MESSAGES)
                .map(|m| message(c, m, -((MESSAGES - m) as i64 * 90 + c as i64 * 7)))
                .collect::<BTreeMap<_, _>>();
            Change::put(
                vec!["glance".into(), "chats".into(), chat_id(c)],
                Data::Map(BTreeMap::from([
                    ("id".to_owned(), Data::String(chat_id(c))),
                    ("title".to_owned(), Data::String(format!("Chat {c}"))),
                    ("muted".to_owned(), Data::Bool(c % 9 == 8)),
                    ("messages".to_owned(), Data::Map(messages)),
                ])),
            )
        })
        .collect()
}

/// The `rep`th message to arrive: every other one in the open chat, and the chat's oldest message
/// leaves, so each chat keeps 50.
pub fn message_arrives(rep: usize) -> (usize, String, Vec<Change>) {
    let c = if rep.is_multiple_of(2) {
        OPEN_CHAT
    } else {
        1 + rep * 31 % (CHATS - 1)
    };
    let n = rep / 2 + MESSAGES;
    let (id, value) = message(c, n, rep as i64 + 1);
    let oldest = message_id(c, n - MESSAGES);
    let mut add = messages_list(c);
    add.push(id.clone());
    let mut drop = messages_list(c);
    drop.push(oldest);
    (c, id, vec![Change::put(add, value), Change::remove(drop)])
}

pub fn chat_path(c: usize) -> Path {
    vec!["glance".into(), "chats".into(), chat_id(c)]
}
