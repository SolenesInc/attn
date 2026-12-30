//! The branches of a chat that is kept in a kernel session.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::path::Path;
use std::sync::Arc;

use attn_harness::chatlog::{
    Add, AgentWork, Applied, Assistant, Batch, Call, CannotGoBack, CannotGoOn, Change, Chat, Data,
    Diff, End, GoBack, Input, InputChange, InputState, Log, Move, Outcome, Place, Ready,
    SessionRef, TaskStep, TreeAt, User, Way,
};
use attn_harness::harness::Choice;
use attn_harness::{Error, cause};
use attn_rt::files::here;
use futures_util::future::BoxFuture;
use tempfile::TempDir;

fn open(folder: &Path) -> Log {
    here(|fs| Log::open(fs, folder.to_str().unwrap(), Arc::new(|_| {}))).unwrap()
}

/// A chat that a harness holds in this session.
async fn chat_of(harness: &str, session: &str) -> (TempDir, Log, Chat) {
    let folder = tempfile::tempdir().unwrap();
    let log = open(folder.path());
    let chat = log.chat("c");
    chat.hold(harness).await.unwrap();
    runs_as(&chat, session).await;
    (folder, log, chat)
}

async fn runs_as(chat: &Chat, session: &str) {
    let batch = Batch {
        agent_session: session.into(),
        ..Batch::default()
    };
    chat.commit(batch).await.unwrap();
}

/// The user's words and what the agent did for them, with the place in its session where that ends.
async fn talks(chat: &Chat, words: &str) -> i64 {
    talks_and(chat, words, Some(words)).await
}

async fn talks_and(chat: &Chat, words: &str, at: Option<&str>) -> i64 {
    let add = |id: &str, data| {
        Change::Add(Add {
            id: format!("{id}/{words}"),
            data,
        })
    };
    let user = User {
        text: words.into(),
        at: 5,
        ..User::default()
    };
    let call = Call {
        diff: Some(Diff {
            added: 3,
            removed: 1,
            ..Diff::default()
        }),
        ..Call::default()
    };
    let end = End {
        outcome: Outcome::ANSWERED,
        ..End::default()
    };
    let said = Assistant {
        text: format!("re {words}"),
        ..Assistant::default()
    };
    let place = at.map(|at| Place {
        entry: format!("end/{words}"),
        at: at.into(),
        ..Place::default()
    });
    let entries = vec![
        add("user", Data::User(user)),
        add("call", Data::Call(Box::new(call))),
        add("said", Data::Assistant(said)),
        add("end", Data::End(end)),
    ];
    let batch = Batch {
        entries,
        places: place.into_iter().collect(),
        ..Batch::default()
    };
    chat.commit(batch).await.unwrap();
    place_of(chat).await
}

async fn place_of(chat: &Chat) -> i64 {
    chat.place().await.unwrap()
}

/// Asks for the place, as a message of the user does.
async fn asks(chat: &Chat, place: i64) -> Result<String, attn_harness::Error> {
    let id = format!("to {place} at {}", chat.head().await.unwrap().position);
    let input = Input {
        id: id.clone(),
        go_back: Some(GoBack {
            to: place,
            ..GoBack::default()
        }),
        ..Input::default()
    };
    changes(chat, InputChange::Take(Box::new(input))).await?;
    Ok(id)
}

async fn changes(chat: &Chat, change: InputChange) -> Result<(), attn_harness::Error> {
    let batch = Batch {
        inputs: vec![change],
        ..Batch::default()
    };
    chat.commit(batch).await.map(drop)
}

/// Turns the chat of this harness to the place that an input has ready.
struct Turns(String);

impl AgentWork for Turns {
    fn drain(self: Arc<Self>, _: TaskStep) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin(async { panic!("nothing reads a journal") })
    }

    fn start(self: Arc<Self>, _: String, _: TaskStep) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin(async { panic!("nothing starts an agent") })
    }

    fn stop(self: Arc<Self>, _: String) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin(async { panic!("nothing stops an agent") })
    }

    fn switch(self: Arc<Self>, _: String, _: TaskStep) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin(async { panic!("nothing switches the chat") })
    }

    fn go_back(
        self: Arc<Self>,
        input: String,
        step: TaskStep,
    ) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin(async move { step.turn(&input, &self.0).await.map(drop) })
    }
}

/// Goes on from the place, with what the harness keeps of the turns that leave, and where it opens the next session.
async fn goes(chat: &Chat, place: i64, kept: Option<&str>, opens: Option<&str>) {
    let input = asks(chat, place).await.unwrap();
    let kept = kept.map(|kept| {
        let (session, at) = kept.split_once('@').unwrap_or((kept, ""));
        SessionRef {
            session: session.into(),
            at: at.into(),
        }
    });
    let keeps = InputChange::Keep {
        id: input.clone(),
        kept,
    };
    changes(chat, keeps).await.unwrap();
    let ready = Ready {
        open: opens.map(whole),
        ..Ready::default()
    };
    let id = input.clone();
    changes(chat, InputChange::Ready { id, ready })
        .await
        .unwrap();
    let harness = chat.head().await.unwrap().harness;
    let before = chat.head().await.unwrap().turned_at;
    chat.go_back(&input, Arc::new(Turns(harness)))
        .await
        .unwrap();
    assert!(chat.head().await.unwrap().turned_at > before);
    let sent = Move {
        id: input,
        to: InputState::SENT,
        ..Move::default()
    };
    changes(chat, InputChange::Move(sent)).await.unwrap();
}

fn whole(session: &str) -> SessionRef {
    SessionRef {
        session: session.into(),
        ..SessionRef::default()
    }
}

fn at(session: &str, at: &str) -> SessionRef {
    SessionRef {
        session: session.into(),
        at: at.into(),
    }
}

/// What the user and the agent said, in order.
async fn said(chat: &Chat) -> Vec<String> {
    let read = chat.changed(0).await.unwrap();
    let words = read.entries.iter().filter_map(|entry| match &*entry.data {
        Data::User(user) => Some(user.text.clone()),
        Data::Assistant(said) => Some(said.text.clone()),
        _ => None,
    });
    words.collect()
}

async fn said_on(log: &Log, place: i64) -> Vec<String> {
    said(&log.branch("c", place).await.unwrap().unwrap()).await
}

async fn rows(chat: &Chat) -> Vec<(i64, String)> {
    let read = chat.changed(0).await.unwrap();
    let rows = read.entries.into_iter();
    rows.map(|entry| (entry.seq, entry.id)).collect()
}

/// Each place, the one it follows, and why the chat cannot go on from it.
async fn tree(chat: &Chat) -> Vec<(i64, i64, Option<CannotGoOn>)> {
    let places = chat.tree().await.unwrap().into_iter();
    let places = places.map(|place| (place.entry, place.after, place.why_not));
    places.collect()
}

#[tokio::test]
async fn a_message_from_an_earlier_place_forks_and_the_branch_before_it_stays_readable() {
    let (folder, log, chat) = chat_of("claude", "s1").await;
    let a = talks(&chat, "a").await;
    let b = talks(&chat, "b").await;
    let before = rows(&chat).await;

    goes(&chat, a, Some("s1"), Some("s2")).await;
    let c = talks(&chat, "c").await;
    assert_eq!(said(&chat).await, ["a", "re a", "c", "re c"]);
    assert_eq!(said_on(&log, b).await, ["a", "re a", "b", "re b"]);
    assert_eq!(said_on(&log, a).await, ["a", "re a"]);
    let left = log.branch("c", b).await.unwrap().unwrap();
    assert_eq!(rows(&left).await, before, "a row got another number");
    assert!(b < c);

    let tree_before = tree(&chat).await;
    assert_eq!(tree_before, [(a, 0, None), (b, a, None), (c, a, None)]);
    assert_eq!(
        chat.changed(0).await.unwrap().tree,
        TreeAt {
            place: c,
            branches: 2
        }
    );
    log.close().await;

    let log = open(folder.path());
    let chat = log.chat("c");
    assert_eq!(tree(&chat).await, tree_before);
    assert_eq!(said(&chat).await, ["a", "re a", "c", "re c"]);
    assert_eq!(said_on(&log, b).await, ["a", "re a", "b", "re b"]);
}

#[tokio::test]
async fn a_branch_that_was_left_goes_on_in_its_own_session() {
    let (_folder, log, chat) = chat_of("claude", "s1").await;
    let a = talks(&chat, "a").await;
    let b = talks(&chat, "b").await;
    assert_eq!(
        chat.way(a).await.unwrap(),
        Way {
            keeps: Some("s1".into()),
            cuts: Some(at("s1", "a")),
            ..Way::default()
        }
    );
    goes(&chat, a, Some("s1"), Some("s2")).await;
    assert_eq!(chat.head().await.unwrap().open_from, Some(whole("s2")));
    runs_as(&chat, "s2").await;
    let c = talks(&chat, "c").await;

    assert_eq!(chat.way(b).await.unwrap(), Way::default());
    goes(&chat, b, None, None).await;
    let head = chat.head().await.unwrap();
    assert_eq!((&*head.agent_session, head.open_from), ("s1", None));
    let d = talks(&chat, "d").await;
    assert_eq!(said(&chat).await, ["a", "re a", "b", "re b", "d", "re d"]);
    assert_eq!(said_on(&log, c).await, ["a", "re a", "c", "re c"]);
    assert_eq!(
        tree(&chat).await,
        [(a, 0, None), (b, a, None), (c, a, None), (d, b, None)]
    );
    for session in ["s1", "s2"] {
        assert_eq!(log.holding(session).await.unwrap(), ["c"]);
    }
}

#[tokio::test]
async fn a_message_before_the_first_one_begins_a_conversation_of_its_own() {
    let (folder, log, chat) = chat_of("claude", "s1").await;
    let a = talks(&chat, "a").await;
    assert_eq!(chat.way(0).await.unwrap(), Way::default());
    goes(&chat, 0, None, None).await;
    let head = chat.head().await.unwrap();
    assert_eq!((&*head.agent_session, head.open_from), ("", None));
    runs_as(&chat, "s2").await;
    let b = talks(&chat, "b").await;
    assert_eq!(said(&chat).await, ["b", "re b"]);
    assert_eq!(said_on(&log, a).await, ["a", "re a"]);
    assert!(said_on(&log, 0).await.is_empty());
    let both = [(a, 0, None), (b, 0, None)];
    assert_eq!(tree(&chat).await, both);
    log.close().await;
    let log = open(folder.path());
    assert_eq!(tree(&log.chat("c")).await, both);
}

#[tokio::test]
async fn a_branch_that_its_harness_did_not_keep_can_only_be_read() {
    let (_folder, log, chat) = chat_of("codex", "s1").await;
    let a = talks(&chat, "a").await;
    let b = talks(&chat, "b").await;
    let c = talks(&chat, "c").await;
    goes(&chat, a, None, Some("s1")).await;
    runs_as(&chat, "s1").await;
    let d = talks(&chat, "d").await;

    let gone = Some(CannotGoOn::Gone("codex".into()));
    let unmarked = Some(CannotGoOn::Unmarked);
    let places = [
        (a, 0, unmarked),
        (b, a, gone.clone()),
        (c, b, gone),
        (d, a, None),
    ];
    assert_eq!(tree(&chat).await, places);
    let head = chat.head().await.unwrap();
    for (place, _, why) in places {
        let Some(why) = why else { continue };
        let refused = asks(&chat, place).await.unwrap_err();
        assert_eq!(cause::<CannotGoOn>(&*refused), Some(&why));
    }
    assert_eq!(
        chat.head().await.unwrap(),
        head,
        "a refusal changed the chat"
    );
    assert_eq!(
        said_on(&log, c).await,
        ["a", "re a", "b", "re b", "c", "re c"]
    );
}

#[tokio::test]
async fn a_branch_that_was_kept_elsewhere_is_restored_before_it_goes_on() {
    let (_folder, _log, chat) = chat_of("pi", "s1").await;
    let a = talks(&chat, "a").await;
    let b = talks(&chat, "b").await;
    let c = talks(&chat, "c").await;
    goes(&chat, a, Some("s1@copy-1"), Some("s1")).await;
    runs_as(&chat, "s1").await;
    let d = talks(&chat, "d").await;

    let restores = Way {
        keeps: Some("s1".into()),
        restores: Some(at("s1", "copy-1")),
        cuts: None,
    };
    assert_eq!(chat.way(c).await.unwrap(), restores);
    assert_eq!(
        chat.way(b).await.unwrap(),
        Way {
            cuts: Some(at("s1", "b")),
            ..restores
        }
    );
    goes(&chat, c, Some("s1@copy-2"), Some("s1")).await;
    runs_as(&chat, "s1").await;
    assert_eq!(
        chat.way(d).await.unwrap().restores,
        Some(at("s1", "copy-2"))
    );
    let e = talks(&chat, "e").await;
    assert_eq!(
        tree(&chat).await,
        [
            (a, 0, None),
            (b, a, None),
            (c, b, None),
            (d, a, None),
            (e, c, None)
        ]
    );
}

async fn switches(chat: &Chat, harness: &str, session: &str) {
    let leaves = Batch {
        leaving: Some(Choice {
            harness: harness.into(),
            ..Choice::default()
        }),
        ..Batch::default()
    };
    let before = chat.commit(leaves).await.unwrap().harness;
    chat.park(&before).await.unwrap();
    chat.hold(harness).await.unwrap().unwrap();
    runs_as(chat, session).await;
}

#[tokio::test]
async fn a_session_that_another_branch_would_come_back_to_is_not_cut_under_it() {
    let (_folder, _log, chat) = chat_of("pi", "s1").await;
    let a = talks(&chat, "a").await;
    talks(&chat, "b").await;
    switches(&chat, "codex", "s2").await;
    let c = talks(&chat, "c").await;
    goes(&chat, 0, None, None).await;
    switches(&chat, "pi", "s3").await;
    talks(&chat, "d").await;

    assert_eq!(chat.way(a).await.unwrap().keeps.as_deref(), Some("s1"));
    goes(&chat, a, Some("s1@copy"), Some("s1")).await;
    runs_as(&chat, "s1").await;
    talks(&chat, "e").await;
    switches(&chat, "codex", "s4").await;
    goes(&chat, c, None, None).await;
    switches(&chat, "pi", "").await;
    let head = chat.head().await.unwrap();
    assert_eq!((&*head.agent_session, head.owed), ("", Some(0)));
}

#[tokio::test]
async fn a_place_of_another_harness_can_only_be_read() {
    let (_folder, _log, chat) = chat_of("claude", "s1").await;
    let a = talks(&chat, "a").await;
    let b = talks(&chat, "b").await;
    switches(&chat, "codex", "s2").await;
    let c = talks(&chat, "c").await;
    let d = talks(&chat, "d").await;
    let ran = || Some(CannotGoOn::Ran("claude".into()));
    assert_eq!(
        tree(&chat).await,
        [(a, 0, ran()), (b, a, ran()), (c, b, None), (d, c, None)]
    );
}

#[tokio::test]
async fn a_place_without_a_mark_can_only_be_read() {
    let (_folder, _log, chat) = chat_of("claude", "s1").await;
    let a = talks_and(&chat, "a", None).await;
    let b = talks(&chat, "b").await;
    let unmarked = Some(CannotGoOn::Unmarked);
    assert_eq!(tree(&chat).await, [(a, 0, unmarked), (b, a, None)]);
}

#[tokio::test]
async fn a_chat_that_works_or_that_a_message_waits_in_stays_where_it_is() {
    let (_folder, _log, chat) = chat_of("claude", "s1").await;
    let a = talks(&chat, "a").await;
    talks(&chat, "b").await;
    let refused = async || {
        let refused = asks(&chat, a).await.unwrap_err();
        assert!(cause::<CannotGoBack>(&*refused).is_some(), "{refused}");
    };
    let waits = Input {
        id: "waits".into(),
        ..Input::default()
    };
    let take = InputChange::Take(Box::new(waits));
    changes(&chat, take).await.unwrap();
    refused().await;
    let withdraw = InputChange::Move(Move {
        id: "waits".into(),
        to: InputState::WITHDRAWN,
        ..Move::default()
    });
    changes(&chat, withdraw).await.unwrap();

    let works = Batch {
        entries: vec![Change::Add(Add {
            id: "user/c".into(),
            data: Data::User(User::default()),
        })],
        ..Batch::default()
    };
    chat.commit(works).await.unwrap();
    refused().await;
}

#[tokio::test]
async fn the_tree_tells_what_each_message_said_and_the_lines_its_turns_changed() {
    let (_folder, _log, chat) = chat_of("claude", "s1").await;
    let long = "é".repeat(300);
    let a = talks(&chat, &long).await;
    let b = talks(&chat, "b").await;
    let c = asks(&chat, b).await.unwrap_err();
    assert!(cause::<CannotGoBack>(&*c).is_some());
    goes(&chat, a, Some("s1"), Some("s2")).await;
    let c = talks(&chat, "c").await;
    let tree = chat.tree().await.unwrap();
    assert_eq!(tree[0].said, "é".repeat(200));
    for place in &tree {
        assert_eq!((place.added, place.removed, place.at), (3, 1, 5));
    }
    let versions = |entry| {
        let chat = chat.clone();
        async move {
            let read = chat.changed(0).await.unwrap().entries;
            let entry = read.into_iter().find(|row| row.seq == entry);
            entry.unwrap().versions
        }
    };
    assert_eq!(versions(c).await, [b, c]);
    assert!(versions(a).await.is_empty());
}

#[tokio::test]
async fn a_change_after_the_run_of_a_branch_that_was_left_reaches_every_branch_that_shows_the_row()
{
    let (_folder, log, chat) = chat_of("claude", "s1").await;
    let a = talks(&chat, "a").await;
    let b = talks(&chat, "b").await;
    goes(&chat, a, Some("s1"), Some("s2")).await;
    talks(&chat, "c").await;
    let later = Batch {
        entries: vec![Change::Set {
            id: "said/a".into(),
            data: Data::Assistant(Assistant {
                text: "later".into(),
                ..Assistant::default()
            }),
        }],
        applied: Some(Applied {
            harness: "claude".into(),
            ..Applied::default()
        }),
        ..Batch::default()
    };
    chat.commit(later).await.unwrap();
    assert_eq!(said(&chat).await, ["a", "later", "c", "re c"]);
    assert_eq!(said_on(&log, b).await, ["a", "later", "b", "re b"]);
}
