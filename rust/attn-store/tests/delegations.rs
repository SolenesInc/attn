//! What the values from Go cannot show of delegations: who waits for an operation is woken by its writes, and a seed's
//! change that lost to another says which document it lost on.
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

mod play;

use std::time::SystemTime;

use attn_rt::docstore::{Change, DocError, Schema, Write};
use attn_store::{DelegationChanges, DelegationHandoverSnapshot, SeedChangeEffects, Store};
use play::World;

async fn claim(store: &Store) {
    let handover = DelegationHandoverSnapshot {
        seed_rev: 0,
        tender: None,
    };
    store
        .claim_delegation_operation_with_handover_snapshot(
            "request",
            "operation",
            &attn_protocol::SessionID::new("session"),
            &attn_protocol::SessionID::new("chief"),
            "",
            "{}",
            "",
            "",
            "",
            handover,
            SystemTime::UNIX_EPOCH,
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn every_write_of_an_operation_wakes_who_waits() {
    let dir = tempfile::tempdir().unwrap();
    let mirror = play::new_folder(dir.path(), &[]);
    let world = World::open(dir.path(), &mirror);
    let store = &world.store;
    claim(store).await;
    let changes = DelegationChanges::default();
    let now = SystemTime::UNIX_EPOCH;

    let woken = changes.changed();
    store
        .record_delegation_resolution("request", "s-1", "/srv", "main", "abc", "", now, &changes)
        .await
        .unwrap();
    woken.await;

    let woken = changes.changed();
    store
        .mark_delegation_worktree_owned("request", "/srv/w", "token", now, &changes)
        .await
        .unwrap();
    woken.await;

    let woken = changes.changed();
    store
        .update_delegation_operation(
            "request",
            "completed",
            "done",
            "",
            "",
            "",
            None,
            None,
            now,
            &changes,
        )
        .await
        .unwrap();
    woken.await;
}

#[tokio::test]
async fn a_seed_change_that_lost_says_which_document_it_lost_on() {
    let dir = tempfile::tempdir().unwrap();
    let mirror = play::new_folder(dir.path(), &[]);
    let world = World::open(dir.path(), &mirror);
    let store = &world.store;
    for collection in ["things", "notes"] {
        let schema = Schema::declare("made/up", collection, &[], &[]).unwrap();
        store.documents().define(schema).await.unwrap();
    }
    let write = |collection: &str, expected| Write {
        namespace: "made/up".into(),
        collection: collection.into(),
        id: "a".into(),
        change: Change::Put("{}".into()),
        expected,
    };
    let effects = SeedChangeEffects {
        seed_id: "s-1".into(),
        ..SeedChangeEffects::default()
    };
    let writes = vec![write("things", None), write("notes", Some(3))];

    let refused = store
        .commit_seed_change(writes, Vec::new(), effects, SystemTime::UNIX_EPOCH)
        .await;

    let Err(DocError::Conflict(conflict)) = refused else {
        panic!("not a conflict: {refused:?}");
    };
    let lost_on = (conflict.collection.as_str(), conflict.id.as_str());
    assert_eq!((lost_on, conflict.expected), (("notes", "a"), 3));
}
