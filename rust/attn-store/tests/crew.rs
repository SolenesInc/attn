//! What the values from Go cannot show of the crew's files: what a hook that refuses leaves behind.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

mod play;

use std::time::{Duration, UNIX_EPOCH};

use attn_documents::bot::Bot;
use attn_documents::bot::skills::{SkillFile, SkillFiles};
use attn_protocol::Session;
use attn_store::{
    Adoption, AdoptionOutcome, ArtifactOwner, ArtifactPublish, SkillSave, StoreError,
};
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
    let live = world.store.live_artifacts("profile-work").await.unwrap();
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
        id: "s-1".into(),
        agent: " Claude ".into(),
        directory: "/bots/scout".into(),
        ..Session::default()
    };
    let id = chat.id.clone();
    let added = world.store.add_bot_chat(&id, bot, chat, Vec::new()).await;
    let added = added.unwrap();
    assert_eq!((&added.agent[..], &added.kind[..]), ("claude", "terminal"));
}

#[tokio::test]
async fn a_closed_conversation_is_reopened_only_when_its_session_may_be() {
    let (_dir, world) = a_folder(&[
        "INSERT INTO sessions (id, user_label, directory, agent, host) VALUES ('parent', '', '/srv', 'codex', 'here')",
        "INSERT INTO sessions (id, user_label, directory, agent, host, resume_session_id, closed_at) VALUES ('old', '', '/srv', 'codex', 'here', 'c', '2025-01-01T00:00:00Z')",
    ]);
    let adopt = |can_reopen: fn(&str) -> bool| {
        let adoption = Adoption {
            id: "new".into(),
            parent: "parent".into(),
            conversation: "c".into(),
            reopen: true,
            can_reopen: Some(Box::new(can_reopen)),
            ..Adoption::default()
        };
        world.store.commit_adoption(adoption)
    };
    assert_eq!(adopt(|_| false).await.unwrap(), AdoptionOutcome::default());
    let reopened = AdoptionOutcome {
        session: "old".into(),
        created: false,
        reopened: true,
    };
    assert_eq!(adopt(|session| session == "old").await.unwrap(), reopened);
}

fn a_skill(files: &[(&str, &str)]) -> SkillSave {
    let held = files.iter().map(|(path, content)| {
        let file = SkillFile {
            content: content.as_bytes().to_vec(),
            executable: path.ends_with(".py"),
        };
        (path.to_string(), file)
    });
    SkillSave {
        skill: "compare-a-flat".into(),
        title: "Compare a flat".into(),
        files: held.collect(),
        restored_from: None,
    }
}

#[tokio::test]
async fn an_earlier_version_of_a_skill_comes_back_whole_and_goes_with_its_bot() {
    let (dir, world) = a_folder(&[
        "INSERT INTO sessions (id, user_label, directory, agent, host) VALUES ('chat', '', '/bots/scout', 'claude', 'here')",
        "INSERT INTO bots (id, profile_id, name, folder, session_id, created_at) VALUES ('b-1', 'work', 'Scout', 'scout', 'chat', '')",
    ]);
    let store = &world.store;
    let save = |files: &[(&str, &str)]| store.save_bot_skill("b-1", a_skill(files), Vec::new());

    assert!(save(&[]).await.unwrap().is_none());
    let first = a_skill(&[("SKILL.md", "steps"), ("scripts/fee.py", "print(1)")]);
    let made = store.save_bot_skill("b-1", first.clone(), Vec::new()).await;
    let (before, made) = made.unwrap().unwrap();
    assert!(before.is_none());
    let again = store.save_bot_skill("b-1", first.clone(), Vec::new()).await;
    assert!(again.unwrap().is_none());

    let (before, removed) = save(&[]).await.unwrap().unwrap();
    assert_eq!(before.as_ref(), Some(&made));
    assert!(removed.files.is_empty());
    let restored = store.bot_skill_files("b-1", &made).await.unwrap();
    assert_eq!(restored, first.files);

    for round in 0..10 {
        let steps = format!("steps {round}");
        save(&[("SKILL.md", &steps)]).await.unwrap().unwrap();
    }
    let kept = store.bot_skill_versions("b-1").await.unwrap();
    let numbers: Vec<i64> = kept.iter().map(|version| version.version).collect();
    assert_eq!(numbers, (3..=12).rev().collect::<Vec<_>>());
    let oldest = kept.last().unwrap();
    let files: SkillFiles = store.bot_skill_files("b-1", oldest).await.unwrap();
    assert_eq!(files["SKILL.md"].content, b"steps 0");
    assert!(store.bot_skill_files("b-1", &made).await.is_err());

    store.remove_session("chat", "ask.closed").await;
    assert!(store.bot_skill_versions("b-1").await.unwrap().is_empty());
    assert!(store.bot_skill_files("b-1", oldest).await.is_err());
    drop(dir);
}
