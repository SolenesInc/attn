//! What the values from Go cannot show of the job queue's store: the lock of its one runner, and a job as the runner has it.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

mod play;

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use attn_machine::jobs::{Job, State, Store as _};
use attn_store::JobStore;
use play::World;

fn a_folder() -> (tempfile::TempDir, World) {
    let dir = tempfile::tempdir().unwrap();
    let mirror = play::new_folder(dir.path(), &[]);
    let world = World::open(dir.path(), &mirror);
    (dir, world)
}

fn a_job_store(world: &World, lock_dir: &str) -> JobStore {
    JobStore::new(world.store.clone(), lock_dir, Arc::new(|_| {}))
}

fn at(seconds: u64) -> SystemTime {
    UNIX_EPOCH + Duration::new(seconds, 7)
}

fn a_job(id: &str, kind: &str, state: State) -> Job {
    Job {
        id: id.into(),
        kind: kind.into(),
        unique_key: id.into(),
        priority: 2,
        payload: r#"{"a":"<b>"}"#.into(),
        result: " ".into(),
        state,
        attempts: 1,
        max_attempts: 3,
        scheduled_at: at(10),
        last_error: "no disk".into(),
        last_diagnostic: "tail".into(),
        created_at: at(1),
        updated_at: at(2),
        requeued: true,
        commit_guard: Arc::default(),
    }
}

#[tokio::test]
async fn one_runner_at_a_time_holds_the_job_queue() {
    let (dir, world) = a_folder();
    let lock_dir = dir.path().join("jobs").display().to_string();
    let first = a_job_store(&world, &lock_dir);
    let second = a_job_store(&world, &lock_dir);
    let token = first.acquire_lock().await.unwrap();
    let refused = second.acquire_lock().await.unwrap_err();
    assert!(
        refused.contains("another runner already owns this store"),
        "{refused}"
    );
    first.release_lock("of another".into()).await;
    second.acquire_lock().await.unwrap_err();
    first.release_lock(token).await;
    second.acquire_lock().await.unwrap();
}

#[tokio::test]
async fn a_saved_job_loads_as_it_was_and_only_the_named_kinds_are_eligible() {
    let (dir, world) = a_folder();
    let mut jobs = a_job_store(&world, &dir.path().display().to_string());
    let saved = a_job("j-1", "index", State::Running);
    jobs.save(&saved).await.unwrap();
    jobs.save(&a_job("j-2", "sync", State::Queued))
        .await
        .unwrap();

    let loaded = jobs.load("j-1").await.unwrap().unwrap();
    assert_eq!(loaded.result, "");
    assert_eq!(
        (
            loaded.payload,
            loaded.state,
            loaded.scheduled_at,
            loaded.requeued
        ),
        (saved.payload, State::Running, at(10), true)
    );
    assert_eq!(
        jobs.load_by_key("index", "j-1").await.unwrap().unwrap().id,
        "j-1"
    );
    assert!(jobs.load("nothing").await.unwrap().is_none());

    assert_eq!(jobs.recover_orphans(at(20)).await, Ok(1));
    let eligible = |found: Vec<Job>| found.into_iter().map(|job| job.id).collect::<Vec<_>>();
    assert_eq!(
        jobs.eligible(at(30), 10).await.map(eligible).unwrap(),
        ["j-2", "j-1"]
    );
    jobs.only_kinds(&["index".to_string()]);
    assert_eq!(
        jobs.eligible(at(30), 10).await.map(eligible).unwrap(),
        ["j-1"]
    );
    assert_eq!(jobs.next_scheduled().await, Ok(Some(at(20))));
    jobs.only_kinds(&[]);
    assert_eq!(
        jobs.eligible(at(30), 10).await.map(eligible).unwrap(),
        [""; 0]
    );
    assert_eq!(jobs.next_scheduled().await, Ok(None));
    jobs.delete("j-1").await.unwrap();
    assert_eq!(jobs.list().await.map(eligible).unwrap(), ["j-2"]);
}
