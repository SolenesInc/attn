#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use attn_protocol::{
    AgentInboxBatchResult, QuickCaptureMailbox, QuickCaptureResultMessage, QuickCaptureSendMessage,
    SenderPairDecideMessage, SenderPairDecideResultMessage,
};
use attn_testworld::{App, World};
use rusqlite::Connection;
use serde_json::json;
use uuid::Uuid;

const FROM_BOARD: &str = "Message from the user, sent from the module Board of plans.";
const FROM_PANEL: &str = "Message from the user, sent through Quick Capture. The user is not looking at this session and will see your reply only later.";

fn to(session: &str, words: &str, module: Option<&str>) -> QuickCaptureSendMessage {
    QuickCaptureSendMessage {
        request_id: Some(Uuid::new_v4().to_string()),
        capture_id: Uuid::new_v4().to_string(),
        mailbox: QuickCaptureMailbox {
            kind: attn_protocol::QuickCaptureMailboxKind::Session,
            session_id: Some(attn_protocol::SessionID::new(session)),
            member_id: None,
        },
        content: words.into(),
        module: module.map(Into::into),
        ..QuickCaptureSendMessage::new()
    }
}

fn send(app: &App, message: &QuickCaptureSendMessage) {
    let request = message.request_id.clone().unwrap();
    let answer: QuickCaptureResultMessage = app.request(
        message,
        "quick_capture_result",
        |answer: &QuickCaptureResultMessage| answer.request_id == request,
    );
    assert!(answer.success, "{:?}", answer.error);
}

#[test]
fn a_message_from_a_modules_screen_names_the_module_also_after_a_restart_and_no_other_does() {
    let mut w = World::new(&["claude"]);
    let app = w.trusted_app();
    let agent = w.spawn(&app, "claude", &w.path("plans"), |_| {});
    let run = w.launched(&agent);
    app.await_session(&agent, |session| {
        session.state == attn_protocol::SessionState::Idle
    });

    let boards = to(&agent, "add a database", Some("Board\nof plans"));
    send(&app, &boards);
    let prompt = run.prompted();
    assert!(prompt.starts_with(FROM_BOARD), "{prompt}");
    assert!(prompt.contains("add a database"), "{prompt}");
    run.reply("Added.");
    app.await_session(&agent, |session| {
        session.state != attn_protocol::SessionState::Working
    });

    let panels = to(&agent, "look at this", None);
    send(&app, &panels);
    let prompt = run.prompted();
    assert!(prompt.starts_with(FROM_PANEL), "{prompt}");
    run.reply("Looked.");

    w.restart();
    for (sent, module) in [(&boards, Some("Board\nof plans")), (&panels, None)] {
        let read: AgentInboxBatchResult =
            w.client()
                .run_in(&agent, "agent inbox", json!({"message": sent.capture_id}));
        let item = read.item.expect("the message");
        assert_eq!(item.content, sent.content);
        assert_eq!(item.module.as_deref(), module);
    }
}

fn as_kept_before(agent: &str, capture: &str) -> String {
    format!(
        r#"{{"attachment_ids":[],"capture_id":"{capture}","cmd":"quick_capture_send","content":"from before","mailbox":{{"kind":"session","session_id":"{agent}"}}}}"#
    )
}

#[test]
fn a_message_saved_before_messages_named_modules_reads_and_replays_as_it_did() {
    let mut w = World::new(&["claude"]);
    let app = w.trusted_app();
    let agent = w.spawn(&app, "claude", &w.path("plans"), |_| {});
    app.await_session(&agent, |session| {
        session.state == attn_protocol::SessionState::Idle
    });
    let message = to(&agent, "from before", None);
    send(&app, &message);

    w.stop();
    let home = Connection::open(w.data().join("home.db")).unwrap();
    let old = as_kept_before(&agent, &message.capture_id);
    let changed = home.execute("UPDATE quick_captures SET submission = ?", [old]);
    assert_eq!(changed.unwrap(), 1);
    drop(home);
    w.start();

    let app = w.trusted_app();
    send(&app, &message);
    let read = w.client().run_in::<AgentInboxBatchResult>(
        &agent,
        "agent inbox",
        json!({"message": message.capture_id}),
    );
    let item = read.item.expect("the message");
    assert_eq!((&item.content[..], item.module), ("from before", None));
}

#[test]
fn a_paired_program_cannot_send_as_a_module() {
    let mut w = World::new(&["claude"]);
    let app = w.trusted_app();
    let agent = w.spawn(&app, "claude", &w.path("plans"), |_| {});
    let run = w.launched(&agent);
    app.await_session(&agent, |session| {
        session.state == attn_protocol::SessionState::Idle
    });
    let token = w.client().pair_sender("Script", |asked| {
        let decided: SenderPairDecideResultMessage = app.request(
            &SenderPairDecideMessage {
                request_id: "allow".into(),
                pairing_id: asked.id,
                allow: true,
                ..SenderPairDecideMessage::new()
            },
            "sender_pair_decide_result",
            |_| true,
        );
        assert!(decided.success, "{:?}", decided.error);
    });

    let as_module = QuickCaptureSendMessage {
        sender_token: Some(token.clone()),
        ..to(&agent, "as the board", Some("Board"))
    };
    let refused = w.client().send_capture(&as_module).unwrap_err();
    assert!(refused.contains("cannot name a module"), "{refused}");

    let as_itself = QuickCaptureSendMessage {
        sender_token: Some(token),
        ..to(&agent, "as itself", None)
    };
    w.client().send_capture(&as_itself).unwrap();
    let prompt = run.prompted();
    assert!(prompt.starts_with(FROM_PANEL), "{prompt}");
    assert!(prompt.contains("as itself"), "{prompt}");
}
