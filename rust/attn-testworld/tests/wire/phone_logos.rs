use attn_protocol::{
    HarnessCatalogMessage, SessionCloseResultMessage, SessionClosedMessage, UnregisterMessage,
};
use attn_testworld::{CLAUDE, PLUG, World};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde_json::{Value, json};

#[test]
fn a_phone_reads_agent_logo_hashes_and_fetches_only_offered_monochrome_pngs() {
    let mut w = World::with_cloud_and_env(
        &[CLAUDE, PLUG],
        &[(
            "ATTN_FAKE_PLUG_LOGO",
            r##"{"view":24,"body":"<circle cx='12' cy='12' r='8' fill='#ff5500'/>"}"##,
        )],
    );
    let app = w.app();
    app.await_event("harness_catalog", |catalog: &HarnessCatalogMessage| {
        catalog.harnesses.iter().any(|h| {
            h.id == PLUG
                && h.terminal.as_ref().is_some_and(|t| {
                    t.offered && t.installation == attn_protocol::HarnessInstallation::Installed
                })
        })
    });

    let claude_session = w.claude_chat(&app, "claude-sonnet-fake");
    let plug_session = w.spawn(&app, PLUG, &w.path("plug-work"), |_| {});

    let phone = w.phone(&app);
    let old = w.phone_of_api(&app, 58);

    let session_in = |event: &Value, id: &str| -> Option<Value> {
        event["sessions"]
            .as_array()?
            .iter()
            .find(|s| s["id"] == id)
            .cloned()
    };

    let sessions_event = phone.await_event("sessions", |event| {
        [&claude_session, &plug_session].into_iter().all(|id| {
            session_in(event, id)
                .is_some_and(|s| s["agent_logo"].as_str().is_some_and(|h| !h.is_empty()))
        })
    });
    let claude_hash = session_in(&sessions_event, &claude_session).unwrap()["agent_logo"]
        .as_str()
        .unwrap()
        .to_string();
    let plug_hash = session_in(&sessions_event, &plug_session).unwrap()["agent_logo"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(claude_hash, plug_hash);

    old.await_event("sessions", |event| {
        [&claude_session, &plug_session]
            .into_iter()
            .all(|id| session_in(event, id).is_some_and(|s| s.get("agent_logo").is_none()))
    });

    for (label, hash) in [("claude", &claude_hash), ("plug", &plug_hash)] {
        let req_id = format!("logo-{label}");
        let got = phone.request(
            &json!({
                "cmd": "harness_logo",
                "request_id": req_id,
                "hash": hash,
            }),
            "harness_logo_result",
            &req_id,
        );
        assert_eq!(got["hash"], *hash);
        assert!(
            got.get("error").is_none(),
            "{label} unexpected error: {got}"
        );
        let png = BASE64_STANDARD
            .decode(got["png_base64"].as_str().expect("png_base64"))
            .expect("valid base64");
        assert!(
            png.starts_with(b"\x89PNG\r\n\x1a\n"),
            "{label} expected PNG header, got {:?}",
            &png[..png.len().min(8)]
        );
    }

    for (idx, bad) in ["deadbeef", "", "../etc/passwd"].into_iter().enumerate() {
        let req_id = format!("logo-bad-{idx}");
        let refused = phone.request(
            &json!({
                "cmd": "harness_logo",
                "request_id": req_id,
                "hash": bad,
            }),
            "harness_logo_result",
            &req_id,
        );
        assert!(
            refused["error"].as_str().is_some_and(|e| !e.is_empty()),
            "expected refusal for {bad:?}, got {refused}"
        );
        assert!(
            refused.get("png_base64").is_none(),
            "must not return png for {bad:?}: {refused}"
        );
    }

    let closed_result: SessionCloseResultMessage = app.request(
        &UnregisterMessage {
            id: attn_protocol::SessionID::new(&claude_session),
            ..UnregisterMessage::new()
        },
        "session_close_result",
        |m: &SessionCloseResultMessage| m.session_id.as_str() == claude_session,
    );
    assert!(closed_result.accepted, "close: {:?}", closed_result.error);
    app.await_event("session_closed", |m: &SessionClosedMessage| {
        m.session_ledger_entry.id.as_str() == claude_session
    });

    let closed_new = phone.request(
        &json!({
            "cmd": "sessions_closed",
            "request_id": "closed-59",
            "ids": [&claude_session],
        }),
        "sessions_closed_result",
        "closed-59",
    );
    assert_eq!(closed_new["closed"], json!([&claude_session]));
    assert_eq!(
        closed_new["logos"],
        json!([{"id": &claude_session, "agent_logo": &claude_hash}])
    );

    let closed_old = old.request(
        &json!({
            "cmd": "sessions_closed",
            "request_id": "closed-58",
            "ids": [&claude_session],
        }),
        "sessions_closed_result",
        "closed-58",
    );
    assert_eq!(closed_old["closed"], json!([&claude_session]));
    assert!(
        closed_old.get("logos").is_none(),
        "api 58 must omit closed logos: {closed_old}"
    );
}
