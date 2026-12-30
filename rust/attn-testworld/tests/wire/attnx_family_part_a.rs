#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use attn_harness::harness::chat_anchor;
use attn_protocol::go_values::{STATE_IDLE, STATE_WORKING};
use attn_protocol::{
    DesktopCloseMessage, DesktopCloseTileMessage, DesktopCreateMessage, DesktopShowSessionMessage,
    ProfileActionResultMessage, Session, SessionCloseResultMessage, SessionClosedMessage,
    SessionReopenMessage, SessionReopenResultMessage, UnregisterMessage,
};
use attn_testworld::{App, CLAUDE, World, queried_session};
use rusqlite::{Connection, params};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::connections::{OPEN_AI, enable_attnx, idle_attnx_chat};

fn decode_hex(text: &str) -> Vec<u8> {
    let text = text.trim();
    assert_eq!(text.len() % 2, 0, "hex key must have even length");
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

fn hmac_sha256_hex(key: &[u8], data: &[u8]) -> String {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        let hashed = Sha256::digest(key);
        block[..32].copy_from_slice(&hashed);
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= block[i];
        opad[i] ^= block[i];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(data);
    let inner_hash = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    outer
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn sign_token(w: &World, kind: &str, name: &str) -> String {
    let raw = fs::read_to_string(w.data().join("agent-key")).unwrap();
    let key = decode_hex(&raw);
    let subject = format!("{kind}.{name}");
    let sig = hmac_sha256_hex(&key, subject.as_bytes());
    format!("Bearer {subject}.{sig}")
}

fn mcp_post(addr: &str, authorization: &str, body: &Value) -> (u16, Value) {
    let payload = body.to_string();
    let mut stream = TcpStream::connect(addr).unwrap();
    let req = format!(
        "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nAuthorization: {authorization}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    );
    stream.write_all(req.as_bytes()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (head, raw_body) = response.split_once("\r\n\r\n").unwrap();
    let status: u16 = head
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    if status != 200 {
        return (status, json!({ "status": status, "body": raw_body.trim() }));
    }
    let data = raw_body
        .lines()
        .find_map(|line| line.strip_prefix("data: "))
        .unwrap_or(raw_body.trim());
    (status, serde_json::from_str(data).unwrap())
}

fn mcp_presence(addr: &str, authorization: &str, meta: Option<Value>) -> (u16, Value) {
    let mut params = json!({
        "name": "attn_record",
        "arguments": { "script": "return presence()" }
    });
    if let Some(meta) = meta {
        params["_meta"] = meta;
    }
    mcp_post(
        addr,
        authorization,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": params
        }),
    )
}

fn parse_presence_session(response: &Value) -> String {
    assert!(
        response["error"].is_null() && !response["result"]["isError"].as_bool().unwrap_or(false),
        "expected presence to succeed: {response}"
    );
    let text = response["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .trim();
    let json_text = text
        .strip_prefix("```")
        .and_then(|s| s.strip_suffix("```"))
        .unwrap_or(text)
        .trim();
    let parsed: Value = serde_json::from_str(json_text)
        .unwrap_or_else(|err| panic!("presence JSON parse failed ({err}): {text}"));
    parsed["session_id"].as_str().unwrap().to_owned()
}

fn assert_mcp_refused(status: u16, response: &Value, needle: &str) {
    assert_eq!(
        status, 200,
        "expected JSON-RPC tool refusal, got {response}"
    );
    assert!(
        response["result"]["isError"].as_bool().unwrap_or(false),
        "expected isError=true, got {response}"
    );
    let text = response["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    assert!(
        text.contains(needle),
        "expected refusal containing {needle:?}, got: {text}"
    );
}

fn with_stopped_home_db<T>(w: &mut World, f: impl FnOnce(&Connection) -> T) -> T {
    w.stop();
    let conn = Connection::open(w.data().join("home.db")).unwrap();
    let out = f(&conn);
    drop(conn);
    w.start();
    out
}

fn seed_driver_and_subagent(
    conn: &Connection,
    main_id: &str,
    driver_file: &str,
    root_conversation: i64,
    child_id: &str,
    agent_conversation: i64,
    label: &str,
) {
    let now = "2026-12-30T14:00:00Z";
    let (profile_id, directory, host, launch_intent, lifetime): (
        String,
        String,
        String,
        String,
        String,
    ) = conn
        .query_row(
            "SELECT profile_id, directory, host, launch_intent, lifetime FROM sessions WHERE id = ?",
            [main_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
        )
        .unwrap();
    conn.execute(
        "INSERT OR REPLACE INTO session_drivers (main_session_id, profile_id, driver_file, root_conversation, updated_at)
         VALUES (?, ?, ?, ?, ?)",
        params![main_id, profile_id, driver_file, root_conversation, now],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO sessions
         (id, user_label, agent, kind, lifetime, directory, profile_id, parent_session_id, priority, created_at, host, command_terminal, launch_intent)
         VALUES (?, ?, 'attnx', 'chat', ?, ?, ?, '', 0, ?, ?, 0, ?)",
        params![
            child_id,
            label,
            lifetime,
            directory,
            profile_id,
            now,
            host,
            launch_intent
        ],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO session_runtime
         (session_id, state, state_since, state_updated_at, last_seen, branch, is_worktree, main_repo, repository, repository_origin, live, agent)
         SELECT ?, 'idle', ?, ?, ?, COALESCE(branch, ''), COALESCE(is_worktree, 0), main_repo, COALESCE(repository, ''), COALESCE(repository_origin, ''), 1, 'attnx'
         FROM (SELECT 1) LEFT JOIN session_runtime ON session_runtime.session_id = ?",
        params![child_id, now, now, now, main_id],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO session_links
         (session_id, profile_id, main_session_id, driver_file, root_conversation, agent_conversation, parent_session_id, origin_program, separate, archived, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, NULL, 0, 0, ?)",
        params![
            child_id,
            profile_id,
            main_id,
            driver_file,
            root_conversation,
            agent_conversation,
            main_id,
            now
        ],
    )
    .unwrap();
}

fn acted(app: &App, command: &impl Serialize, request: &str) -> ProfileActionResultMessage {
    let result = |told: &ProfileActionResultMessage| told.request_id == request;
    let told = app.request(command, "profile_action_result", result);
    assert!(told.success, "{request}: {:?}", told.error);
    told
}

fn pane_for(w: &mut World, session_id: &str) -> Option<(String, String)> {
    let app = w.app();
    let desktops = app.initial.desktops.as_deref().unwrap_or(&[]);
    for desktop in desktops {
        if let Some(pane) = desktop.panes.iter().find(|p| p.session_id == session_id) {
            return Some((desktop.id.clone(), pane.pane_id.clone()));
        }
    }
    None
}

fn open_session_ids(w: &World) -> Vec<String> {
    w.client().query().into_iter().map(|s| s.id).collect()
}

fn spawn_attnx_chat(w: &mut World, app: &App) -> Session {
    idle_attnx_chat(w, app)
}

#[test]
fn chat_driver_credentials_verify_family_actors_beside_legacy_chat_credentials() {
    let mut w = World::with_attnx_providers();
    let app = enable_attnx(&mut w);
    app.set(OPEN_AI, "sk-attnx");
    app.set("modules_enabled", "true");
    let main_a = spawn_attnx_chat(&mut w, &app);
    let main_b = spawn_attnx_chat(&mut w, &app);
    w.disconnect(app);

    let child_a_id = format!("sub-a-{}", main_a.id);
    let child_b_id = format!("sub-b-{}", main_b.id);
    let driver_a = format!("{}.db", main_a.id);
    let driver_b = format!("{}.db", main_b.id);

    with_stopped_home_db(&mut w, |conn| {
        seed_driver_and_subagent(
            conn,
            &main_a.id,
            &driver_a,
            1,
            &child_a_id,
            2,
            "Researcher A",
        );
        seed_driver_and_subagent(
            conn,
            &main_b.id,
            &driver_b,
            1,
            &child_b_id,
            2,
            "Researcher B",
        );
    });

    let _app = w.app();
    let addr = w.addr();
    let legacy_chat_a = sign_token(&w, "c", &main_a.id);
    let driver_token_a = sign_token(&w, "d", &format!("{}:{driver_a}", main_a.id));

    let (status, legacy_tools) = mcp_post(
        &addr,
        &legacy_chat_a,
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }),
    );
    assert_eq!(status, 200);
    let legacy_record_desc = legacy_tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "attn_record")
        .unwrap()["description"]
        .as_str()
        .unwrap();
    assert!(
        legacy_record_desc.contains("chat_place"),
        "legacy CHAT credential should keep chat_place: {legacy_record_desc}"
    );
    let (status, resp) = mcp_presence(&addr, &legacy_chat_a, None);
    assert_eq!(status, 200);
    assert_eq!(parse_presence_session(&resp), main_a.id);

    let (status, driver_tools) = mcp_post(
        &addr,
        &driver_token_a,
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }),
    );
    assert_eq!(status, 200);
    let driver_record_desc = driver_tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "attn_record")
        .unwrap()["description"]
        .as_str()
        .unwrap();
    assert!(
        driver_record_desc.contains("chat_place"),
        "CHAT_DRIVER credential should preserve is_chat / chat_place: {driver_record_desc}"
    );

    let (status, resp) = mcp_presence(&addr, &driver_token_a, None);
    assert_mcp_refused(status, &resp, "missing attn/actor");

    let (status, resp) = mcp_presence(
        &addr,
        &driver_token_a,
        Some(json!({
            "attn/actor": {
                "root": 1,
                "conversation": 1,
                "session": main_a.id,
                "anchor": chat_anchor(&main_a.id),
            }
        })),
    );
    assert_eq!(status, 200);
    assert_eq!(parse_presence_session(&resp), main_a.id);

    let (status, resp) = mcp_presence(
        &addr,
        &driver_token_a,
        Some(json!({
            "attn/actor": {
                "root": 1,
                "conversation": 2,
                "session": child_a_id,
                "anchor": chat_anchor(&child_a_id),
            }
        })),
    );
    assert_eq!(status, 200);
    assert_eq!(parse_presence_session(&resp), child_a_id);

    let (status, resp) = mcp_presence(
        &addr,
        &driver_token_a,
        Some(json!({
            "attn/actor": {
                "root": 1,
                "conversation": 2,
                "session": child_a_id,
                "anchor": chat_anchor(&main_a.id),
            }
        })),
    );
    assert_mcp_refused(status, &resp, "anchor does not match");

    let (status, resp) = mcp_presence(
        &addr,
        &driver_token_a,
        Some(json!({
            "attn/actor": {
                "root": 99,
                "conversation": 2,
                "session": child_a_id,
            }
        })),
    );
    assert_mcp_refused(status, &resp, "does not match active root");

    let (status, resp) = mcp_presence(
        &addr,
        &driver_token_a,
        Some(json!({
            "attn/actor": {
                "root": 1,
                "conversation": 77,
                "session": child_a_id,
            }
        })),
    );
    assert_mcp_refused(
        status,
        &resp,
        "does not match this driver, root, or profile",
    );

    for (target, conv, expected) in [
        (
            &child_b_id,
            2,
            "does not match this driver, root, or profile",
        ),
        (&main_b.id, 1, "not linked to chat"),
    ] {
        let (status, resp) = mcp_presence(
            &addr,
            &driver_token_a,
            Some(json!({
                "attn/actor": {
                    "root": 1,
                    "conversation": conv,
                    "session": target,
                }
            })),
        );
        assert_mcp_refused(status, &resp, expected);
    }

    let ran = w.attn_in_terminal(
        &w.path("shop"),
        &chat_anchor(&child_a_id),
        &["presence", "--json"],
    );
    assert!(ran.accepted, "presence failed: {}", ran.stderr);
    let parsed: Value = serde_json::from_str(&ran.stdout).unwrap();
    assert_eq!(parsed["session_id"].as_str(), Some(child_a_id.as_str()));

    drop(_app);
    with_stopped_home_db(&mut w, |conn| {
        conn.execute(
            "UPDATE session_links SET archived = 1 WHERE session_id = ?",
            [&child_a_id],
        )
        .unwrap();
    });
    let _app = w.app();
    let (status, resp) = mcp_presence(
        &addr,
        &driver_token_a,
        Some(json!({
            "attn/actor": {
                "root": 1,
                "conversation": 2,
                "session": child_a_id,
            }
        })),
    );
    assert_mcp_refused(status, &resp, "archived");

    drop(_app);
    with_stopped_home_db(&mut w, |conn| {
        conn.execute(
            "UPDATE session_drivers SET driver_file = 'rotated-driver.db' WHERE main_session_id = ?",
            [&main_a.id],
        )
        .unwrap();
    });
    let _app = w.app();
    let (status, resp) = mcp_presence(
        &addr,
        &driver_token_a,
        Some(json!({
            "attn/actor": {
                "root": 1,
                "conversation": 1,
                "session": main_a.id,
            }
        })),
    );
    assert_eq!(status, 401, "expected 401 for stale driver file: {resp}");
}

#[test]
fn linked_family_tile_close_whole_family_close_and_ledger_resume() {
    let mut w = World::with_attnx_providers_beside(&[CLAUDE]);
    let app = enable_attnx(&mut w);
    app.set(OPEN_AI, "sk-attnx");
    let main_a = spawn_attnx_chat(&mut w, &app);
    let solo = spawn_attnx_chat(&mut w, &app);

    let cli = w.client();
    let delegated = cli.delegate(
        &main_a.id,
        CLAUDE,
        "terminal",
        &w.path("shop"),
        "Independent task",
    );
    let run = w.next_launched();
    run.reply("Ready. <!-- attn:state=idle -->");
    app.await_session(&delegated.session_id, |s| s.state == STATE_IDLE);
    w.disconnect(app);

    let child_a_id = format!("sub-a-{}", main_a.id);
    let driver_a = format!("{}.db", main_a.id);
    with_stopped_home_db(&mut w, |conn| {
        seed_driver_and_subagent(conn, &main_a.id, &driver_a, 1, &child_a_id, 2, "Helper");
    });

    let app = w.app();
    acted(
        &app,
        &DesktopShowSessionMessage {
            session_id: child_a_id.clone(),
            request_id: "show-child".into(),
            ..DesktopShowSessionMessage::default()
        },
        "show-child",
    );

    let (child_desktop, child_tile) = pane_for(&mut w, &child_a_id).expect("child tile");
    acted(
        &app,
        &DesktopCloseTileMessage {
            desktop_id: child_desktop,
            tile_id: child_tile,
            request_id: "close-child-tile".into(),
            ..DesktopCloseTileMessage::default()
        },
        "close-child-tile",
    );
    w.settle();
    assert!(pane_for(&mut w, &child_a_id).is_none());
    assert!(open_session_ids(&w).contains(&child_a_id));

    let (main_desktop, main_tile) = pane_for(&mut w, &main_a.id).expect("main tile");
    acted(
        &app,
        &DesktopCloseTileMessage {
            desktop_id: main_desktop,
            tile_id: main_tile,
            request_id: "close-main-tile".into(),
            ..DesktopCloseTileMessage::default()
        },
        "close-main-tile",
    );
    w.settle();
    assert!(pane_for(&mut w, &main_a.id).is_none());
    assert!(open_session_ids(&w).contains(&main_a.id));

    let (solo_desktop, solo_tile) = pane_for(&mut w, &solo.id).expect("solo tile");
    acted(
        &app,
        &DesktopCloseTileMessage {
            desktop_id: solo_desktop,
            tile_id: solo_tile,
            request_id: "close-solo-tile".into(),
            ..DesktopCloseTileMessage::default()
        },
        "close-solo-tile",
    );
    app.await_event("session_closed", |closed: &SessionClosedMessage| {
        closed.session_ledger_entry.id == solo.id
    });
    assert!(!open_session_ids(&w).contains(&solo.id));

    app.send(&UnregisterMessage {
        id: child_a_id.clone(),
        ..UnregisterMessage::new()
    });
    let close_res: SessionCloseResultMessage = app
        .await_event("session_close_result", |res: &SessionCloseResultMessage| {
            res.session_id == child_a_id
        });
    assert!(close_res.accepted, "{:?}", close_res.error);
    app.await_event("session_closed", |closed: &SessionClosedMessage| {
        closed.session_ledger_entry.id == child_a_id
    });
    app.await_event("session_closed", |closed: &SessionClosedMessage| {
        closed.session_ledger_entry.id == main_a.id
    });
    w.settle();
    let open = open_session_ids(&w);
    assert!(!open.contains(&child_a_id));
    assert!(!open.contains(&main_a.id));
    assert!(
        open.contains(&delegated.session_id),
        "independent delegation must remain open: {open:?}"
    );

    let ran = w.attn_in_terminal(
        &w.path("shop"),
        &chat_anchor(&child_a_id),
        &["presence", "--json"],
    );
    assert!(
        !ran.accepted && ran.stderr.contains("is not showing a session"),
        "closed subagent must be rejected as not showing a session: stdout={} stderr={}",
        ran.stdout,
        ran.stderr
    );

    let reopen_child = SessionReopenMessage {
        request_id: Some("reopen-child".into()),
        session_id: child_a_id.clone(),
        ..SessionReopenMessage::new()
    };
    let reopened: SessionReopenResultMessage = app.request(
        &reopen_child,
        "session_reopen_result",
        |res: &SessionReopenResultMessage| {
            Some(&res.request_id) == reopen_child.request_id.as_ref()
        },
    );
    assert!(reopened.success, "{:?}", reopened.error);
    assert_eq!(reopened.result.unwrap().session_id, child_a_id);
    let open = open_session_ids(&w);
    assert!(open.contains(&main_a.id), "main_a must reopen: {open:?}");
    assert!(open.contains(&child_a_id), "child_a must reopen: {open:?}");
    assert!(
        pane_for(&mut w, &child_a_id).is_some(),
        "child_a must have a tile"
    );
    assert!(
        pane_for(&mut w, &main_a.id).is_none(),
        "main_a stays off-desktop"
    );
    let main_reopened = queried_session(&w.client(), &main_a.id);
    assert_eq!(main_reopened.id, main_a.id);

    let self_close = w.attn_in_terminal(
        &w.path("shop"),
        &chat_anchor(&child_a_id),
        &["agent", "close", "--self", "-m", "subagent self close"],
    );
    assert!(
        !self_close.accepted,
        "subagent must not close the chat it works for: stdout={} stderr={}",
        self_close.stdout, self_close.stderr
    );
    let main_closes_child = w.attn_in_terminal(
        &w.path("shop"),
        &chat_anchor(&main_a.id),
        &["agent", "close", &child_a_id, "-m", "main closes subagent"],
    );
    assert!(
        !main_closes_child.accepted,
        "main must not close itself by naming its subagent: stdout={} stderr={}",
        main_closes_child.stdout, main_closes_child.stderr
    );
    let open = open_session_ids(&w);
    assert!(open.contains(&main_a.id));
    assert!(open.contains(&child_a_id));

    app.send(&UnregisterMessage {
        id: main_a.id.clone(),
        ..UnregisterMessage::new()
    });
    app.await_event("session_closed", |closed: &SessionClosedMessage| {
        closed.session_ledger_entry.id == main_a.id
    });
    w.settle();

    w.advance(Duration::from_hours(29 * 24));
    let reopen_main = SessionReopenMessage {
        request_id: Some("reopen-main".into()),
        session_id: main_a.id.clone(),
        ..SessionReopenMessage::new()
    };
    let reopened: SessionReopenResultMessage = app.request(
        &reopen_main,
        "session_reopen_result",
        |res: &SessionReopenResultMessage| Some(&res.request_id) == reopen_main.request_id.as_ref(),
    );
    assert!(reopened.success, "{:?}", reopened.error);
    assert_eq!(reopened.result.unwrap().session_id, main_a.id);
    let open = open_session_ids(&w);
    assert!(open.contains(&main_a.id));
    assert!(open.contains(&child_a_id));
    assert!(
        pane_for(&mut w, &main_a.id).is_some(),
        "main_a must have a tile"
    );
    assert!(
        pane_for(&mut w, &child_a_id).is_none(),
        "child_a stays off-desktop"
    );

    app.send(&UnregisterMessage {
        id: main_a.id.clone(),
        ..UnregisterMessage::new()
    });
    app.await_event("session_closed", |closed: &SessionClosedMessage| {
        closed.session_ledger_entry.id == main_a.id
    });
    w.settle();

    w.advance(Duration::from_hours(31 * 24));
    w.advance(Duration::from_hours(2));
    w.settle();
    let expired_reopen = SessionReopenMessage {
        request_id: Some("reopen-expired".into()),
        session_id: main_a.id.clone(),
        ..SessionReopenMessage::new()
    };
    let expired: SessionReopenResultMessage = app.request(
        &expired_reopen,
        "session_reopen_result",
        |res: &SessionReopenResultMessage| {
            Some(&res.request_id) == expired_reopen.request_id.as_ref()
        },
    );
    assert!(
        !expired.success,
        "kept chat log must expire after 30 days: {expired:?}"
    );
}

#[test]
fn protected_family_member_blocks_whole_family_close_and_desktop_close_preserves_subagent() {
    let mut w = World::with_attnx_providers();
    let app = enable_attnx(&mut w);
    app.set(OPEN_AI, "sk-attnx");
    app.set("modules_enabled", "true");
    app.set("bots_enabled", "true");
    app.set("new_chat_harness", "attnx");
    let bot: Value = w.client().run("bot new", json!({"name": "Ledger"}));
    let main_id = bot["session_id"].as_str().unwrap().to_owned();
    let main_a = app.await_session(&main_id, |s| s.state == STATE_IDLE);
    let profile_id = main_a.profile_id.clone();
    w.disconnect(app);

    let child_a_id = format!("sub-a-{}", main_a.id);
    let driver_a = format!("{}.db", main_a.id);
    with_stopped_home_db(&mut w, |conn| {
        seed_driver_and_subagent(
            conn,
            &main_a.id,
            &driver_a,
            1,
            &child_a_id,
            2,
            "Protected helper",
        );
    });

    let app = w.app();
    let created = acted(
        &app,
        &DesktopCreateMessage {
            profile_id: profile_id.clone(),
            request_id: "new-desktop".into(),
            shortcut_slot: Some(2),
            ..DesktopCreateMessage::default()
        },
        "new-desktop",
    );
    let second_desktop_id = created.profile.unwrap().current_desktop_id;
    let shown = acted(
        &app,
        &DesktopShowSessionMessage {
            session_id: child_a_id.clone(),
            request_id: "show-child-d2".into(),
            ..DesktopShowSessionMessage::default()
        },
        "show-child-d2",
    );
    let rev = shown
        .desktops
        .iter()
        .flatten()
        .find(|d| d.id == second_desktop_id)
        .map(|d| d.revision)
        .unwrap_or_default();
    acted(
        &app,
        &DesktopCloseMessage {
            desktop_id: second_desktop_id,
            expected_revision: rev,
            request_id: "close-d2".into(),
            ..DesktopCloseMessage::default()
        },
        "close-d2",
    );
    w.settle();
    assert!(pane_for(&mut w, &child_a_id).is_none());
    assert!(
        open_session_ids(&w).contains(&child_a_id),
        "closing a desktop must leave a linked subagent running off-desktop"
    );

    app.send(&UnregisterMessage {
        id: child_a_id.clone(),
        request_id: Some("close-protected".into()),
        ..UnregisterMessage::new()
    });
    let close_res: SessionCloseResultMessage = app
        .await_event("session_close_result", |res: &SessionCloseResultMessage| {
            res.session_id == child_a_id
        });
    assert!(
        !close_res.accepted,
        "protected family member must block closing child_a"
    );
    assert!(
        close_res
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("bot is removed"),
        "unexpected close error: {:?}",
        close_res.error
    );
    let open = open_session_ids(&w);
    assert!(open.contains(&main_a.id));
    assert!(open.contains(&child_a_id));
}

#[test]
fn failed_member_close_still_ends_mains_driver_process_and_closes_siblings() {
    let mut w = World::with_attnx_providers();
    let app = enable_attnx(&mut w);
    app.set(OPEN_AI, "sk-attnx");
    let main_a = spawn_attnx_chat(&mut w, &app);
    w.disconnect(app);

    let stuck_child = format!("sub-stuck-{}", main_a.id);
    let ok_child = format!("sub-ok-{}", main_a.id);
    let driver_a = format!("{}.db", main_a.id);
    with_stopped_home_db(&mut w, |conn| {
        seed_driver_and_subagent(conn, &main_a.id, &driver_a, 1, &stuck_child, 2, "Stuck");
        seed_driver_and_subagent(conn, &main_a.id, &driver_a, 1, &ok_child, 3, "Sibling");
        let trigger = format!(
            "CREATE TRIGGER refuse_stuck_child_close BEFORE UPDATE OF closed_at ON sessions
             WHEN NEW.id = '{stuck_child}' AND NEW.closed_at <> ''
             BEGIN SELECT RAISE(ABORT, 'simulated member close failure'); END;"
        );
        conn.execute_batch(&trigger).unwrap();
    });

    let app = w.app();
    let idle = queried_session(&w.client(), &main_a.id);
    app.say_to_chat(&main_a.id, "hello");
    let working = app.await_state_after(&idle, |s| s.state == STATE_WORKING);
    app.await_state_after(&working, |s| s.state == STATE_IDLE);

    app.send(&UnregisterMessage {
        id: main_a.id.clone(),
        request_id: Some("close-main-with-stuck-child".into()),
        ..UnregisterMessage::new()
    });
    let close_res: SessionCloseResultMessage = app
        .await_event("session_close_result", |res: &SessionCloseResultMessage| {
            res.session_id == main_a.id
        });
    assert!(close_res.accepted, "{:?}", close_res.error);
    app.await_event("session_closed", |closed: &SessionClosedMessage| {
        closed.session_ledger_entry.id == main_a.id
    });
    app.await_event("session_closed", |closed: &SessionClosedMessage| {
        closed.session_ledger_entry.id == ok_child
    });
    w.await_no_agents_running();
    let open = open_session_ids(&w);
    assert!(!open.contains(&main_a.id));
    assert!(!open.contains(&ok_child));
}
