#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;
use std::path::Path;
use std::time::Duration;

use attn_protocol::{
    DelegateAssignment, DelegateMessage, DelegateResult, DesktopCloseTileMessage,
    DesktopShowSessionMessage, ProfileActionResultMessage, Session, SessionCloseResultMessage,
    SessionClosedMessage, SessionRegisteredMessage, SessionReopen, SessionState, UnregisterMessage,
};
use attn_testworld::{App, CLAUDE, CODEX, Client, OPENCODE, World};
use serde::Serialize;
use serde_json::{Value, json};

use crate::bot_branches::a_bot_and_its_routine;
use crate::connections::{OPEN_AI, enable_attnx, idle_attnx_chat};

fn acted(app: &App, command: &impl Serialize, request: &str) -> ProfileActionResultMessage {
    let told = app.request(
        command,
        "profile_action_result",
        |m: &ProfileActionResultMessage| m.request_id == request,
    );
    assert!(told.success, "{request}: {:?}", told.error);
    told
}

fn find_session(cli: &Client, id: &str) -> Option<Session> {
    cli.query().into_iter().find(|s| s.id.as_str() == id)
}

fn await_started_session(app: &App, parent: &str, title: &str) -> Session {
    app.await_event("session_registered", |m: &SessionRegisteredMessage| {
        m.session
            .dispatcher_session_id
            .as_ref()
            .map(attn_protocol::SessionID::as_str)
            == Some(parent)
            && m.session.label == title
    })
    .session
}

fn close_session_via_app(w: &World, app: &App, id: &str) {
    let teardown = w.pause_at("session-teardown-finished");
    let released = w.pause_at("session-close-released");
    let result: SessionCloseResultMessage = app.request(
        &UnregisterMessage {
            id: attn_protocol::SessionID::new(id),
            ..UnregisterMessage::new()
        },
        "session_close_result",
        |m: &SessionCloseResultMessage| m.session_id.as_str() == id,
    );
    assert!(result.accepted, "close {id}: {:?}", result.error);
    app.await_event("session_closed", |m: &SessionClosedMessage| {
        m.session_ledger_entry.id.as_str() == id
    });
    teardown.held().release();
    teardown.disarm();
    released.held().release();
    released.disarm();
}

#[test]
fn started_chat_opens_hidden_hides_on_close_tile_closes_alone_and_handles_closed_parent() {
    let mut w = World::with_attnx_providers();
    let app = enable_attnx(&mut w);
    app.set(OPEN_AI, "sk-attnx");
    let main = idle_attnx_chat(&w, &app);
    let cli = w.client();

    cli.try_start_server_conversation(main.id.as_str(), "conv-a", Some("Helper A"), true)
        .unwrap();
    let child_a = await_started_session(&app, main.id.as_str(), "Helper A");
    assert_eq!(child_a.hidden, Some(true));
    assert_eq!(child_a.parent_session_id, None);
    assert_eq!(child_a.seed_id, None);
    assert!(app.pane(child_a.id.as_str()).is_none());

    cli.try_start_server_conversation(main.id.as_str(), "conv-a", Some("Helper A"), true)
        .unwrap();
    assert_eq!(
        cli.query().iter().filter(|s| s.label == "Helper A").count(),
        1,
        "starting the same conversation twice must be idempotent"
    );

    acted(
        &app,
        &DesktopShowSessionMessage {
            request_id: "show-a".into(),
            session_id: child_a.id.clone(),
            ..DesktopShowSessionMessage::new()
        },
        "show-a",
    );
    let (desktop_id, tile_id) = app.pane(child_a.id.as_str()).expect("Helper A tile opened");
    let shown_a = find_session(&cli, child_a.id.as_str()).unwrap();
    assert_ne!(shown_a.hidden, Some(true));

    acted(
        &app,
        &DesktopCloseTileMessage {
            request_id: "close-tile-a".into(),
            desktop_id,
            tile_id,
            ..DesktopCloseTileMessage::new()
        },
        "close-tile-a",
    );
    assert!(app.pane(child_a.id.as_str()).is_none());
    let hidden_a =
        find_session(&cli, child_a.id.as_str()).expect("Close tile must keep Helper A open");
    assert_eq!(hidden_a.hidden, Some(true));

    cli.try_start_server_conversation(child_a.id.as_str(), "conv-b", Some("Helper B"), true)
        .unwrap();
    let child_b = await_started_session(&app, child_a.id.as_str(), "Helper B");
    assert_eq!(child_b.hidden, Some(true));

    close_session_via_app(&w, &app, child_a.id.as_str());
    assert!(find_session(&cli, child_a.id.as_str()).is_none());
    assert!(
        find_session(&cli, main.id.as_str()).is_some(),
        "closing Helper A must leave main open"
    );
    let live_b =
        find_session(&cli, child_b.id.as_str()).expect("closing Helper A must leave Helper B open");
    assert_eq!(live_b.dispatcher_session_id.as_ref(), Some(&child_a.id));
    let closed_above_b = live_b.closed_dispatchers.as_deref().unwrap_or(&[]);
    assert_eq!(closed_above_b.len(), 1);
    assert_eq!(closed_above_b[0].entry.id, child_a.id);
    assert_eq!(
        closed_above_b[0].dispatcher_session_id.as_ref(),
        Some(&main.id)
    );

    cli.try_start_server_conversation(child_a.id.as_str(), "conv-c", Some("Helper C"), true)
        .unwrap();
    let child_c = await_started_session(&app, child_a.id.as_str(), "Helper C");
    assert_eq!(child_c.hidden, Some(true));
    let live_c = find_session(&cli, child_c.id.as_str()).unwrap();
    let closed_above_c = live_c.closed_dispatchers.as_deref().unwrap_or(&[]);
    assert_eq!(closed_above_c.len(), 1);
    assert_eq!(closed_above_c[0].entry.id, child_a.id);
    assert_eq!(
        closed_above_c[0].dispatcher_session_id.as_ref(),
        Some(&main.id)
    );

    close_session_via_app(&w, &app, child_b.id.as_str());
    assert!(find_session(&cli, child_b.id.as_str()).is_none());

    cli.try_start_server_conversation(main.id.as_str(), "conv-b", Some("Helper B"), true)
        .unwrap();
    let reopened_b = await_started_session(&app, child_a.id.as_str(), "Helper B");
    assert_eq!(
        reopened_b.id, child_b.id,
        "reopen must bring back the same session row"
    );
    assert_eq!(
        reopened_b.dispatcher_session_id.as_ref(),
        Some(&child_a.id),
        "reopen must preserve original started_by"
    );

    close_session_via_app(&w, &app, main.id.as_str());
    assert!(find_session(&cli, main.id.as_str()).is_none());
    assert!(
        find_session(&cli, child_c.id.as_str()).is_some(),
        "closing main must close only main now that family-close machinery is gone"
    );

    let err = cli
        .try_start_server_conversation(
            child_a.id.as_str(),
            "conv-after-root-closed",
            Some("Too Late"),
            true,
        )
        .unwrap_err();
    assert!(
        err.contains("session is closed"),
        "starting under a closed chain with no open ancestor must fail: {err}"
    );
}

fn delegate_attnx_chat(cli: &Client, from: &str, cwd: &Path, brief: &str) -> DelegateResult {
    fs::create_dir_all(cwd).unwrap();
    cli.delegate_request(&DelegateMessage {
        source_session_id: Some(attn_protocol::SessionID::new(from)),
        agent: Some("attnx".into()),
        kind: Some(attn_protocol::SessionKind::Chat),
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

fn reopen_verdict(cli: &Client, id: &str) -> SessionReopen {
    let shown: Value = cli.run("session show", json!({"id": id}));
    serde_json::from_value(shown["reopen"].clone()).unwrap()
}

#[test]
fn a_closed_started_chat_can_come_back_for_thirty_days() {
    let mut w = World::with_attnx_providers();
    let app = enable_attnx(&mut w);
    app.set(OPEN_AI, "sk-attnx");
    let main = idle_attnx_chat(&w, &app);
    let cli = w.client();
    cli.try_start_server_conversation(main.id.as_str(), "conv-a", Some("Helper A"), true)
        .unwrap();
    let child = await_started_session(&app, main.id.as_str(), "Helper A");
    app.pick_for_chat(child.id.as_str(), "attnx", "openai/gpt-6.1-terra");
    app.say_to_chat(child.id.as_str(), "count the rows");
    w.await_chat_prompt("count the rows");
    let working = app.await_state_after(&child, |s| s.state == SessionState::Working);
    app.await_state_after(&working, |s| s.state == SessionState::Idle);
    close_session_via_app(&w, &app, child.id.as_str());

    for (passed, comes_back) in [
        (Duration::from_hours(2), true),
        (Duration::from_hours(29 * 24), true),
        (Duration::from_hours(25), false),
    ] {
        w.advance(passed);
        let verdict = reopen_verdict(&cli, child.id.as_str());
        assert_eq!(verdict.reopenable, comes_back, "{passed:?}: {verdict:?}");
    }
}

#[test]
fn an_agent_that_a_bots_worker_started_is_the_bots_worker_too() {
    let mut w = World::with_attnx_providers_beside(&[CODEX]);
    let app = enable_attnx(&mut w);
    app.set(OPEN_AI, "sk-attnx");
    let cli = w.client();
    let [bot, _] = a_bot_and_its_routine(&w, &app, &cli);
    let worker = delegate_attnx_chat(&cli, &bot, &w.path("shop"), "Count the rows");
    let of_bot = app
        .await_session(worker.session_id.as_str(), |s| s.worker_of.is_some())
        .worker_of;

    let worker = worker.session_id.as_str();
    cli.try_start_server_conversation(worker, "conv-a", Some("Helper A"), true)
        .unwrap();
    let helper = await_started_session(&app, worker, "Helper A");
    assert_eq!(helper.worker_of, of_bot);

    let grandchild = helper.id.as_str();
    cli.try_start_server_conversation(grandchild, "conv-b", Some("Helper B"), true)
        .unwrap();
    let below = await_started_session(&app, grandchild, "Helper B");
    assert_eq!(below.worker_of, of_bot);
}

#[test]
fn started_terminal_opens_tile_and_closes_on_close_tile() {
    let mut w = World::new(&[OPENCODE]);
    let app = w.app();
    let cli = w.client();
    let shop = w.path("shop");

    let parent_id = w.spawn(&app, OPENCODE, &shop, |_| {});
    let _ = app.terminal(&parent_id);
    app.type_line(&parent_id, "prompt child reply hi");
    app.await_session(&parent_id, |s| s.state == attn_protocol::SessionState::Idle);

    let opencode_db_path = fs::read_dir(w.data().join("opencode"))
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path().join("opencode.db"))
        .find(|path| path.is_file())
        .expect("fake OpenCode server must write opencode.db");
    let opencode_db: Value =
        serde_json::from_str(&fs::read_to_string(&opencode_db_path).unwrap()).unwrap();
    let child_conv = opencode_db["sessions"]
        .as_object()
        .unwrap()
        .iter()
        .find_map(|(id, session)| {
            session["parentID"]
                .as_str()
                .filter(|parent| !parent.is_empty())
                .map(|_| id.clone())
        })
        .expect("fake OpenCode server must hold the subagent conversation");

    cli.try_start_server_conversation(&parent_id, &child_conv, Some("OpenCode Helper"), true)
        .unwrap();
    let child = await_started_session(&app, &parent_id, "OpenCode Helper");
    let _ = app.terminal(child.id.as_str());
    let shown = app.await_session(child.id.as_str(), |s| s.hidden != Some(true));
    assert_ne!(shown.hidden, Some(true));

    let (desktop_id, tile_id) = app
        .pane(child.id.as_str())
        .expect("started terminal must open with a tile");

    acted(
        &app,
        &DesktopCloseTileMessage {
            request_id: "close-terminal-tile".into(),
            desktop_id,
            tile_id,
            ..DesktopCloseTileMessage::new()
        },
        "close-terminal-tile",
    );
    app.await_event("session_closed", |m: &SessionClosedMessage| {
        m.session_ledger_entry.id == child.id
    });
    assert!(find_session(&cli, child.id.as_str()).is_none());
    assert!(find_session(&cli, &parent_id).is_some());
}

#[test]
fn mixed_delegation_and_started_chain_projects_together_and_governs_agent_close() {
    let mut w = World::with_attnx_providers_beside(&[CLAUDE]);
    let app = enable_attnx(&mut w);
    app.set(OPEN_AI, "sk-attnx");
    let cli = w.client();

    let shop = w.path("shop");
    let orch_id = w.spawn(&app, CLAUDE, &shop, |_| {});
    let orch_run = w.next_launched();
    orch_run.reply("Ready. <!-- attn:state=idle -->");
    app.await_session(&orch_id, |s| s.state == attn_protocol::SessionState::Idle);

    let main_del = delegate_attnx_chat(&cli, &orch_id, &shop, "Main chat");
    app.await_session(main_del.session_id.as_str(), |s| {
        s.state == attn_protocol::SessionState::Idle
    });

    cli.try_start_server_conversation(
        main_del.session_id.as_str(),
        "conv-a",
        Some("Agent A"),
        true,
    )
    .unwrap();
    let child_a = await_started_session(&app, main_del.session_id.as_str(), "Agent A");

    cli.try_start_server_conversation(
        main_del.session_id.as_str(),
        "conv-s",
        Some("Sibling S"),
        true,
    )
    .unwrap();
    let sibling_s = await_started_session(&app, main_del.session_id.as_str(), "Sibling S");

    let builder_del = cli.delegate(child_a.id.as_str(), CLAUDE, "terminal", &shop, "Leaf build");
    let builder_run = w.next_launched();
    builder_run.reply("Ready. <!-- attn:state=idle -->");
    app.await_session(builder_del.session_id.as_str(), |s| {
        s.state == attn_protocol::SessionState::Idle
    });

    let refusal_sibling = cli.refusal_as(
        sibling_s.id.as_str(),
        "agent close",
        json!({"target": child_a.id, "reason": "not my child"}),
    );
    assert!(
        refusal_sibling.message.contains("delegation-chain rule"),
        "sibling must be refused: {refusal_sibling:?}"
    );

    let refusal_parent = cli.refusal_as(
        child_a.id.as_str(),
        "agent close",
        json!({"target": main_del.session_id, "reason": "cannot close parent"}),
    );
    assert!(
        refusal_parent.message.contains("delegation-chain rule"),
        "child must be refused closing parent: {refusal_parent:?}"
    );

    let closed_s: Value = cli.run_in(
        &orch_id,
        "agent close",
        json!({"target": sibling_s.id, "reason": "ancestor closes started child"}),
    );
    assert_eq!(
        closed_s["target_session_id"].as_str(),
        Some(sibling_s.id.as_str())
    );
    app.await_event("session_closed", |m: &SessionClosedMessage| {
        m.session_ledger_entry.id == sibling_s.id
    });

    let closed_a: Value = cli.run_in(
        child_a.id.as_str(),
        "agent close",
        json!({"self": true, "reason": "done"}),
    );
    assert_eq!(
        closed_a["target_session_id"].as_str(),
        Some(child_a.id.as_str())
    );
    app.await_event("session_closed", |m: &SessionClosedMessage| {
        m.session_ledger_entry.id == child_a.id
    });

    assert!(find_session(&cli, main_del.session_id.as_str()).is_some());
    let leaf = find_session(&cli, builder_del.session_id.as_str())
        .expect("closing Agent A must leave its delegated builder running");
    assert_eq!(leaf.dispatcher_session_id.as_ref(), Some(&child_a.id));
    let closed_above = leaf.closed_dispatchers.as_deref().unwrap_or(&[]);
    assert_eq!(closed_above.len(), 1);
    assert_eq!(closed_above[0].entry.id, child_a.id);
    assert_eq!(
        closed_above[0].dispatcher_session_id.as_ref(),
        Some(&main_del.session_id)
    );
}

#[test]
fn start_on_outpost_replicates_to_home_and_supports_closed_parent() {
    let mut home = World::with_attnx_providers();
    let outpost = World::with_attnx_providers();
    let app = enable_attnx(&mut home);
    app.set(OPEN_AI, "sk-attnx");
    let paired = home.pair_outpost(&app, "studio", &outpost);

    let home_main = idle_attnx_chat(&home, &app);

    let shop = outpost.path("shop");
    let spawned = home.try_spawn(&app, "attnx", &shop, |spawn| {
        spawn.host = Some(paired.id.clone());
        spawn.kind = Some(attn_protocol::SessionKind::Chat);
    });
    assert!(
        spawned.success,
        "spawn outpost attnx chat: {:?}",
        spawned.error
    );
    let outpost_main_id = spawned.id;
    app.await_session(outpost_main_id.as_str(), |s| {
        s.state == attn_protocol::SessionState::Idle
    });

    let home_cli = home.client();
    let outpost_cli = outpost.client();
    outpost_cli
        .try_start_server_conversation(
            outpost_main_id.as_str(),
            "outpost-conv-a",
            Some("Outpost A"),
            true,
        )
        .unwrap();
    let outpost_a = await_started_session(&app, outpost_main_id.as_str(), "Outpost A");
    assert_eq!(outpost_a.host.as_deref(), Some(paired.id.as_str()));
    assert_eq!(outpost_a.hidden, Some(true));
    assert!(
        outpost_cli.query().iter().any(|s| s.id == outpost_a.id),
        "outpost mirror must receive the started session copy"
    );
    app.pick_for_chat(outpost_a.id.as_str(), "attnx", "openai/gpt-6.1-terra");
    app.say_to_chat(outpost_a.id.as_str(), "count the rows");
    outpost.await_chat_prompt("count the rows");
    let working = app.await_state_after(&outpost_a, |s| s.state == SessionState::Working);
    app.await_state_after(&working, |s| s.state == SessionState::Idle);

    close_session_via_app(&home, &app, outpost_a.id.as_str());
    assert!(find_session(&home_cli, outpost_a.id.as_str()).is_none());

    outpost_cli
        .try_start_server_conversation(
            outpost_a.id.as_str(),
            "outpost-conv-b",
            Some("Outpost B"),
            true,
        )
        .unwrap();
    let outpost_b = await_started_session(&app, outpost_a.id.as_str(), "Outpost B");
    assert_eq!(outpost_b.host.as_deref(), Some(paired.id.as_str()));
    assert_eq!(outpost_b.hidden, Some(true));
    let closed_above = outpost_b.closed_dispatchers.as_deref().unwrap_or(&[]);
    assert_eq!(closed_above.len(), 1);
    assert_eq!(closed_above[0].entry.id, outpost_a.id);
    assert_eq!(
        closed_above[0].dispatcher_session_id.as_ref(),
        Some(&outpost_main_id)
    );

    let err = outpost_cli
        .try_start_server_conversation(
            home_main.id.as_str(),
            "wrong-host",
            Some("Wrong Host"),
            true,
        )
        .unwrap_err();
    assert!(
        err.contains("does not run on studio"),
        "outpost must not start under a home session: {err}"
    );
}
