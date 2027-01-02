#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::time::Duration;

use attn_protocol::{
    DelegateAssignment, DelegateAssignmentKind, DelegateMessage, KeptConversationDeletedBy,
    KeptConversationKeepMessage, KeptConversationListMessage, KeptConversationListResult,
};
use attn_testworld::{App, CLAUDE, Client, World};
use serde_json::{Value, json};

use crate::bot_worker_rules::closes;

const KEEP_PASS: Duration = Duration::from_secs(60 * 60);

#[test]
fn a_pinned_conversation_is_copied_and_the_copy_goes_once_it_is_let_go() {
    let mut w = World::with_env(&[CLAUDE], &[("ATTN_CONVERSATION_KEEP_GRACE_DAYS", "0")]);
    let (app, cli) = (w.app(), w.client());
    let folder = w.path("api");
    std::fs::create_dir_all(&folder).unwrap();
    let delegated = cli.delegate_request(&DelegateMessage {
        request_id: "investigate".into(),
        cwd: folder.to_str().unwrap().into(),
        agent: Some(CLAUDE.into()),
        assignment: DelegateAssignment {
            kind: DelegateAssignmentKind::New,
            brief: Some("Investigate the tracked task.".into()),
            ..DelegateAssignment::default()
        },
        ..DelegateMessage::new()
    });
    let session = delegated.session_id.as_str();
    let run = w.launched(session);
    run.prompted();
    let conversation = run.conversation_id();
    let wither = json!({"seed": delegated.seed_id, "reason": "finished"});
    let _: Value = cli.run_as(session, "seed wither", wither);
    closes(&app, session);
    w.settle();
    assert_eq!(listed(&cli, false).rows.len(), 0, "nothing names it");

    keep(&cli, conversation, true);
    let pinned = refetched_when_told_until_a_copy_shows(&app, &cli);
    let archive = w.data().join("conversations").join(CLAUDE);
    let archive = archive.join(format!("{conversation}.tar.zst"));
    assert!(archive.exists());
    let [row] = &pinned.rows[..] else {
        panic!("{pinned:?}");
    };
    let copy = row.kept.as_ref().unwrap();
    assert!(copy.pinned_at.is_some(), "{pinned:?}");
    assert!(row.seeds.is_empty(), "{pinned:?}");
    assert_eq!(copy.delete_after, None);
    assert_eq!((pinned.count, pinned.stored_bytes), (1, copy.bytes));
    assert_eq!(pinned.next_delete_after, None);

    keep(&cli, &session[..8], false);
    w.settle();
    let released = listed(&cli, false);
    let copy = released.rows[0].kept.as_ref().unwrap();
    assert_eq!(copy.pinned_at, None);
    assert!(copy.delete_after.is_some(), "{released:?}");
    assert_eq!(released.next_delete_after, copy.delete_after);

    w.advance(KEEP_PASS);
    let left = listed(&cli, false);
    assert_eq!((left.count, left.stored_bytes, left.rows.len()), (0, 0, 0));
    assert_eq!(left.next_delete_after, None);
    let deleted = listed(&cli, true);
    let [row] = &deleted.rows[..] else {
        panic!("{deleted:?}");
    };
    let by = row.kept.as_ref().unwrap().deleted_by.clone();
    assert_eq!(by, Some(KeptConversationDeletedBy::Sweep));
    assert!(!archive.exists());
}

fn refetched_when_told_until_a_copy_shows(app: &App, cli: &Client) -> KeptConversationListResult {
    loop {
        app.await_event("kept_conversations_changed", |_: &Value| true);
        let listed = listed(cli, false);
        if listed.count > 0 {
            return listed;
        }
    }
}

fn keep(cli: &Client, named: &str, keep: bool) {
    let answer = cli.answer(&KeptConversationKeepMessage {
        session_id: named.into(),
        keep,
        ..KeptConversationKeepMessage::new()
    });
    assert!(answer.ok, "{:?}", answer.error);
}

fn listed(cli: &Client, deleted: bool) -> KeptConversationListResult {
    let answer = cli.answer(&KeptConversationListMessage {
        include_deleted: Some(deleted),
        ..KeptConversationListMessage::new()
    });
    assert!(answer.ok, "{:?}", answer.error);
    answer.kept_conversation_list_result.unwrap()
}
