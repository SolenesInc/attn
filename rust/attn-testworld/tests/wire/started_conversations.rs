#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;
use std::path::Path;

use attn_protocol::{
    DelegateAssignment, DelegateMessage, DelegateResult, DesktopCloseTileMessage,
    DesktopShowSessionMessage, ProfileActionResultMessage, Session, SessionClosedMessage,
    SessionID, SessionKind, SessionListMessage, SessionState,
};
use attn_testworld::{App, CLAUDE, CODEX, Client, Reply, World, said};
use serde::Serialize;
use serde_json::{Value, json};

use crate::attnx_agents::{await_agent, spawns};
use crate::attnx_server::{chat_on, says, with_server};
use crate::bot_branches::a_bot_and_its_routine;
use crate::bot_worker_rules::{closes, reopens};
use crate::connections::idle_attnx_chat;

fn acted(app: &App, command: &impl Serialize, request: &str) {
    let told = app.request(
        command,
        "profile_action_result",
        |m: &ProfileActionResultMessage| m.request_id == request,
    );
    assert!(told.success, "{request}: {:?}", told.error);
}

fn find_session(cli: &Client, id: &SessionID) -> Option<Session> {
    cli.query().into_iter().find(|s| s.id == *id)
}

fn is_idle(s: &Session) -> bool {
    s.state == SessionState::Idle
}

/// The model of the chat that is told `words` starts an agent of each name and task.
fn starts(w: &World, words: &str, agents: &[(&str, &str)]) {
    let spawn = |(name, task): &(&str, &str)| spawns(&format!("spawn {name}"), name, task);
    let mut replies: Vec<_> = agents.iter().map(spawn).collect();
    replies.push(Reply::Whole(said("Asked.")));
    w.model().answers(words, replies);
}

fn assert_only_closed_above(session: &Session, closed: &Session, above: &SessionID) {
    let entries = session.closed_dispatchers.as_deref().unwrap_or(&[]);
    assert_eq!(session.dispatcher_session_id.as_ref(), Some(&closed.id));
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].entry.id, closed.id);
    assert_eq!(entries[0].dispatcher_session_id.as_ref(), Some(above));
}

#[test]
fn an_agents_chat_opens_hidden_hides_when_its_tile_closes_and_closes_alone() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let cli = w.client();
    starts(&w, "ask a helper", &[("Helper A", "ask one below")]);
    starts(&w, "ask one below", &[("Helper B", "count the shelves")]);
    let main = idle_attnx_chat(&w, &app);
    says(&app, &main, "ask a helper");
    let agent = await_agent(&app, &main, "Helper A");
    let below = await_agent(&app, &agent, "Helper B");
    for session in [&agent, &below] {
        assert_eq!(session.hidden, Some(true));
        assert_eq!(session.parent_session_id, None);
        assert_eq!(session.seed_id, None);
        assert!(app.pane(session.id.as_str()).is_none());
        app.await_session(session.id.as_str(), is_idle);
    }

    let show = DesktopShowSessionMessage {
        request_id: "show".into(),
        session_id: agent.id.clone(),
        ..DesktopShowSessionMessage::new()
    };
    acted(&app, &show, "show");
    let (desktop_id, tile_id) = app.pane(agent.id.as_str()).expect("its tile opened");
    assert_ne!(find_session(&cli, &agent.id).unwrap().hidden, Some(true));
    let close_tile = DesktopCloseTileMessage {
        request_id: "close-tile".into(),
        desktop_id,
        tile_id,
        ..DesktopCloseTileMessage::new()
    };
    acted(&app, &close_tile, "close-tile");
    assert!(app.pane(agent.id.as_str()).is_none());
    let hidden = find_session(&cli, &agent.id).expect("closing its tile keeps the agent open");
    assert_eq!(hidden.hidden, Some(true));

    closes(&app, agent.id.as_str());
    w.settle();
    assert!(find_session(&cli, &agent.id).is_none());
    assert!(find_session(&cli, &main.id).is_some());
    let left = find_session(&cli, &below.id).expect("the agent below stays open");
    assert_only_closed_above(&left, &agent, &main.id);

    reopens(&app, agent.id.as_str());
    w.settle();
    let back = find_session(&cli, &agent.id).expect("the agent is open again");
    assert_eq!(back.dispatcher_session_id.as_ref(), Some(&main.id));

    closes(&app, main.id.as_str());
    w.settle();
    assert!(find_session(&cli, &agent.id).is_some());
    assert!(find_session(&cli, &below.id).is_some());
}

fn delegate_attnx_chat(cli: &Client, from: &str, cwd: &Path, brief: &str) -> DelegateResult {
    fs::create_dir_all(cwd).unwrap();
    cli.delegate_request(&DelegateMessage {
        source_session_id: Some(SessionID::new(from)),
        agent: Some("attnx".into()),
        kind: Some(SessionKind::Chat),
        model: Some("openai/gpt-6.1-terra".into()),
        cwd: cwd.to_str().unwrap().into(),
        request_id: format!("delegate {brief}"),
        assignment: DelegateAssignment {
            kind: attn_protocol::DelegateAssignmentKind::New,
            brief: Some(brief.into()),
            ..DelegateAssignment::default()
        },
        ..DelegateMessage::new()
    })
}

#[test]
fn an_agent_that_a_bots_worker_started_is_the_bots_worker_too() {
    let mut w = World::with_attnx_providers_beside(&[CODEX]);
    let app = with_server(&mut w);
    let cli = w.client();
    let [bot, _] = a_bot_and_its_routine(&w, &app, &cli);
    starts(&w, "Ask a helper", &[("Helper A", "ask one below")]);
    starts(&w, "ask one below", &[("Helper B", "count the shelves")]);
    let worker = delegate_attnx_chat(&cli, &bot, &w.path("shop"), "Ask a helper");
    let worker = app.await_session(worker.session_id.as_str(), |s| s.worker_of.is_some());

    let agent = await_agent(&app, &worker, "Helper A");
    assert_eq!(agent.worker_of, worker.worker_of);
    let below = await_agent(&app, &agent, "Helper B");
    assert_eq!(below.worker_of, worker.worker_of);
}

#[test]
fn the_agents_of_a_delegated_chat_may_close_what_runs_below_them_and_nothing_else() {
    let mut w = World::with_attnx_providers_beside(&[CLAUDE]);
    let app = with_server(&mut w);
    let cli = w.client();
    let shop = w.path("shop");
    let top = w.spawn(&app, CLAUDE, &shop, |_| {});
    w.next_launched().reply("Ready. <!-- attn:state=idle -->");
    app.await_session(&top, is_idle);
    let helpers = [("Agent A", "stand by"), ("Agent S", "stand by too")];
    starts(&w, "Ask two helpers", &helpers);
    let main = delegate_attnx_chat(&cli, &top, &shop, "Ask two helpers").session_id;
    let main = find_session(&cli, &main).unwrap();
    let agent = await_agent(&app, &main, "Agent A");
    let sibling = await_agent(&app, &main, "Agent S");
    for id in [&main.id, &agent.id, &sibling.id] {
        app.await_session(id.as_str(), is_idle);
    }
    let leaf = cli.delegate(agent.id.as_str(), CLAUDE, "terminal", &shop, "Leaf build");
    w.next_launched().reply("Ready. <!-- attn:state=idle -->");
    app.await_session(leaf.session_id.as_str(), is_idle);

    for (caller, target) in [(&sibling, &agent), (&agent, &main)] {
        let close = json!({"target": target.id, "reason": "not below"});
        let refusal = cli.refusal_as(caller.id.as_str(), "agent close", close);
        let refused = refusal.message.contains("delegation-chain rule");
        assert!(refused, "{refusal:?}");
    }
    let is_closed = |id: &SessionID| {
        let id = id.clone();
        move |m: &SessionClosedMessage| m.session_ledger_entry.id == id
    };
    let close = json!({"target": sibling.id, "reason": "done with it"});
    let _: Value = cli.run_in(&top, "agent close", close);
    app.await_event("session_closed", is_closed(&sibling.id));
    let close = json!({"self": true, "reason": "done"});
    let _: Value = cli.run_in(agent.id.as_str(), "agent close", close);
    app.await_event("session_closed", is_closed(&agent.id));

    assert!(find_session(&cli, &main.id).is_some());
    let leaf = find_session(&cli, &leaf.session_id).expect("the delegated agent goes on");
    assert_only_closed_above(&leaf, &agent, &main.id);
}

#[test]
fn an_agent_that_attnx_starts_on_an_outpost_shows_at_home_with_the_closed_chat_above_it() {
    let mut outpost = World::with_attnx_server();
    with_server(&mut outpost);
    let mut home = World::with_attnx_server();
    let app = with_server(&mut home);
    let paired = home.pair_outpost(&app, "studio", &outpost);
    starts(&outpost, "ask a helper", &[("Helper A", "ask one below")]);
    starts(
        &outpost,
        "ask one below",
        &[("Helper B", "count the shelves")],
    );
    let main = chat_on(&home, &app, &outpost, &paired, "");
    says(&app, &main, "ask a helper");
    let agent = await_agent(&app, &main, "Helper A");
    let below = await_agent(&app, &agent, "Helper B");
    for session in [&agent, &below] {
        assert_eq!(session.host.as_deref(), Some(paired.id.as_str()));
        assert_eq!(session.hidden, Some(true));
        assert!(find_session(&outpost.client(), &session.id).is_some());
        app.await_session(session.id.as_str(), is_idle);
    }

    closes(&app, agent.id.as_str());
    home.settle();
    let cli = home.client();
    assert!(find_session(&cli, &agent.id).is_none());
    let left = find_session(&cli, &below.id).expect("the agent below stays open");
    assert_only_closed_above(&left, &agent, &main.id);
}

#[test]
fn a_phone_sees_who_started_an_agent_and_closes_and_reopens_one_alone() {
    let mut w = World::with_cloud_and_attnx_providers();
    let app = with_server(&mut w);
    let phone = w.phone(&app);
    starts(&w, "ask a helper", &[("Helper A", "ask one below")]);
    starts(&w, "ask one below", &[("Helper B", "count the shelves")]);
    let main = idle_attnx_chat(&w, &app);
    says(&app, &main, "ask a helper");
    let agent = await_agent(&app, &main, "Helper A");
    let below = await_agent(&app, &agent, "Helper B");
    for id in [&agent.id, &below.id] {
        app.await_session(id.as_str(), is_idle);
    }
    let shown = |told: &Value, id: &SessionID| {
        let sessions = told["sessions"].as_array().unwrap();
        sessions.iter().find(|s| s["id"] == id.as_str()).cloned()
    };
    let ends = |cmd: &str, id: &str| {
        let request = format!("{cmd} {id}");
        let asked = json!({"cmd": cmd, "request_id": request, "session_id": id});
        phone.request(&asked, &format!("{cmd}_result"), &request)["error"].clone()
    };

    assert!(ends("session_close", agent.id.as_str()).is_null());
    let told = phone.await_event("sessions", |told| {
        shown(told, &agent.id).is_none()
            && shown(told, &below.id).is_some_and(|s| !s["closed_dispatchers"].is_null())
    });
    let left = shown(&told, &below.id).unwrap();
    assert_eq!(left["dispatcher_session_id"], agent.id.as_str());
    let above = &left["closed_dispatchers"][0];
    assert_eq!(above["id"], agent.id.as_str());
    assert_eq!(above["title"], "Helper A");
    assert_eq!(above["dispatcher_session_id"], main.id.as_str());
    assert!(shown(&told, &main.id).is_some());
    let again = ends("session_close", agent.id.as_str());
    assert_eq!(again.as_str(), Some("This agent is already closed."));
    assert!(ends("session_reopen", "s-elsewhere").is_string());

    assert!(ends("session_reopen", agent.id.as_str()).is_null());
    let told = phone.await_event("sessions", |told| shown(told, &agent.id).is_some());
    let back = shown(&told, &agent.id).unwrap();
    assert_eq!(back["dispatcher_session_id"], main.id.as_str());
}

#[test]
fn the_ledger_pages_through_started_agents_as_entries_of_their_own() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let cli = w.client();
    starts(&w, "ask a helper", &[("Helper A", "ask one below")]);
    starts(&w, "ask one below", &[("Helper B", "count the shelves")]);
    let main = idle_attnx_chat(&w, &app);
    says(&app, &main, "ask a helper");
    let agent = await_agent(&app, &main, "Helper A");
    let below = await_agent(&app, &agent, "Helper B");
    for id in [&below.id, &agent.id, &main.id] {
        let mut screen = app.watch_chat(id.as_str());
        screen.await_row(|row| row["text"] == "Fine.");
    }
    w.settle();
    closes(&app, agent.id.as_str());
    w.settle();

    let page = |before: Option<String>| {
        cli.session_list(&SessionListMessage {
            all: Some(true),
            limit: Some(1),
            reopen: Some(true),
            before,
            ..SessionListMessage::new()
        })
    };
    let (mut listed, mut reopenable) = (Vec::new(), Vec::new());
    let mut next = Some(page(None));
    while let Some(read) = next {
        listed.extend(read.entries.into_iter().map(|entry| entry.id));
        let offers = read.reopen.into_iter().flatten();
        let offers = offers.filter(|offer| offer.reopen.reopenable);
        reopenable.extend(offers.map(|offer| offer.session_id));
        next = read.next_before.map(|before| page(Some(before)));
    }
    for id in [&main.id, &agent.id, &below.id] {
        assert_eq!(listed.iter().filter(|one| *one == id).count(), 1);
    }
    assert_eq!(reopenable, [agent.id]);
}
