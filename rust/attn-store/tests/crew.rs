//! What the values from Go cannot show of the crew's files: what a hook that refuses leaves behind.
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

mod play;

use std::time::{Duration, UNIX_EPOCH};

use attn_documents::bot::Bot;
use attn_protocol::Session;
use attn_store::{ArtifactOwner, ArtifactPublish, StartOutcome, StartedConversation, StoreError};
use play::World;

fn a_folder(statements: &[&str]) -> (tempfile::TempDir, World) {
    let dir = tempfile::tempdir().unwrap();
    let mirror = play::new_folder(dir.path(), &[]);
    let statements: Vec<String> = statements.iter().map(|sql| sql.to_string()).collect();
    play::execute(&dir.path().join("home.db"), &statements);
    let world = World::open(dir.path(), &mirror);
    (dir, world)
}

#[tokio::test]
async fn a_version_whose_bytes_were_not_kept_is_not_written() {
    let (_dir, world) = a_folder(&[]);
    let publishing = ArtifactPublish {
        new_id: "a".into(),
        profile_id: "profile-work".into(),
        owner: ArtifactOwner {
            seed_id: "s-1".into(),
            session_id: String::new(),
        },
        name: "page".into(),
        sha256: "sha".into(),
        bytes: 1,
        states: None,
        width: 0,
        by: "session".into(),
        at: UNIX_EPOCH + Duration::from_secs(1),
    };
    let keep = |_: &str| Err(StoreError::new("the disk is full"));
    let refused = world
        .store
        .publish_artifact(publishing, keep, |_| unreachable!("nothing was published"))
        .await;
    assert_eq!(refused.unwrap_err().to_string(), "the disk is full");
    let live = world
        .store
        .for_profile("profile-work")
        .live_artifacts()
        .await
        .unwrap();
    assert!(live.is_empty());
}

#[tokio::test]
async fn the_session_of_a_bot_chat_is_handed_back_as_it_was_saved() {
    let (_dir, world) = a_folder(&[]);
    let bot = Bot {
        id: "b-1".into(),
        name: "Scout".into(),
        folder: "/bots/scout".into(),
        ..Bot::default()
    };
    let chat = Session {
        id: attn_protocol::SessionID::new("s-1"),
        agent: " Claude ".into(),
        directory: "/bots/scout".into(),
        ..Session::default()
    };
    let id = chat.id.clone();
    let added = world.store.add_bot_chat(&id, bot, chat, Vec::new()).await;
    let added = added.unwrap();
    assert_eq!(
        (&added.agent[..], added.kind.as_str()),
        ("claude", "terminal")
    );
}

#[tokio::test]
async fn a_closed_conversation_is_reopened_only_when_its_session_may_be() {
    let (_dir, world) = a_folder(&[
        "INSERT INTO sessions (id, user_label, directory, agent, host) VALUES ('parent', '', '/srv', 'codex', 'here')",
        "INSERT INTO sessions (id, user_label, directory, agent, host, resume_session_id, closed_at) VALUES ('old', '', '/srv', 'codex', 'here', 'c', '2025-01-01T00:00:00Z')",
    ]);
    let start = |can_reopen: fn(&str) -> bool| {
        let started = StartedConversation {
            id: attn_protocol::SessionID::new("new"),
            parent: attn_protocol::SessionID::new("parent"),
            conversation: "c".into(),
            reopen: true,
            can_reopen: Some(Box::new(can_reopen)),
            ..StartedConversation::default()
        };
        world.store.commit_started_conversation(started)
    };
    assert_eq!(start(|_| false).await.unwrap(), StartOutcome::default());
    let reopened = StartOutcome {
        session: attn_protocol::SessionID::new("old"),
        created: false,
        reopened: true,
    };
    assert_eq!(start(|session| session == "old").await.unwrap(), reopened);
}
