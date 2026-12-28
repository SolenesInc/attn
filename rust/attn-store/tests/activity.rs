//! What the values from Go cannot show of the job queue's store: the lock of its one runner, and a job as the runner has it.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

mod play;

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use attn_machine::jobs::{Job, State, Store as _, Which};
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

async fn save(jobs: &JobStore, job: &Job) {
    let kept = job.clone();
    let change = Box::new(move |_| Ok(Some(kept)));
    jobs.change(Which::id(&job.id), change).await.unwrap();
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
    save(&jobs, &saved).await;
    save(&jobs, &a_job("j-2", "sync", State::Queued)).await;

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

    let queued = |job| Job {
        state: State::Queued,
        scheduled_at: at(20),
        ..job
    };
    assert_eq!(jobs.change_running(Box::new(queued)).await, Ok(1));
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

#[tokio::test]
async fn changes_of_one_job_at_the_same_time_each_see_the_other() {
    let (dir, world) = a_folder();
    let jobs = a_job_store(&world, &dir.path().display().to_string());
    let one_more = |found: Option<Job>| {
        let attempts = found.map_or(0, |job| job.attempts);
        Ok(Some(Job {
            attempts: attempts + 1,
            ..a_job("j-1", "index", State::Queued)
        }))
    };
    let by_key = || jobs.change(Which::key("index", "j-1"), Box::new(one_more));
    let changes = (0..20).map(|_| tokio::spawn(by_key()));
    for change in changes.collect::<Vec<_>>() {
        change.await.unwrap().unwrap();
    }
    assert_eq!(jobs.load("j-1").await.unwrap().unwrap().attempts, 20);

    let refused = jobs.change(Which::id("j-1"), Box::new(|_| Err("not this one".into())));
    assert_eq!(refused.await.unwrap_err(), "not this one");
    let left = jobs.change(Which::id("j-1"), Box::new(|_| Ok(None)));
    assert!(left.await.unwrap().is_none());
    assert_eq!(jobs.load("j-1").await.unwrap().unwrap().attempts, 20);

    let keyless = |id: &str| Job {
        unique_key: String::new(),
        ..a_job(id, "sync", State::Queued)
    };
    save(&jobs, &keyless("j-2")).await;
    save(&jobs, &keyless("j-3")).await;
    assert!(jobs.load_by_key("sync", "").await.unwrap().is_none());
    assert_eq!(jobs.list().await.unwrap().len(), 3);
}
