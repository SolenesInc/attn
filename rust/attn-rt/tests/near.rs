#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
//! What work that stays near the database may count on.
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

mod world;

use attn_rt::Lifetime;
use attn_rt::db::{Database, DbError};
use futures_util::StreamExt;
use futures_util::stream::FuturesUnordered;
use tokio::sync::oneshot;
use world::{World, soon};

async fn reading_thread(db: &Database) -> String {
    let named = |_: &rusqlite::Transaction| Ok::<_, DbError>(world::thread_name());
    db.read(named).await.unwrap()
}

async fn snapshot_thread(db: &Database) -> String {
    let named = |_: &rusqlite::Transaction| Ok::<_, DbError>(world::thread_name());
    db.snapshot(named).await.unwrap()
}

#[tokio::test]
async fn the_reads_of_a_task_run_where_the_task_is() {
    let world = World::new();
    let db = world.open();
    let life = Lifetime::near(db.clone());
    let (tell, told) = oneshot::channel();
    life.go("reads", async move {
        let before = world::thread_name();
        let read = reading_thread(&db).await;
        let here = world::thread_name();
        let _ = tell.send((before, [read, here, snapshot_thread(&db).await]));
    });
    let (before, reading) = soon("the reads", told).await.unwrap();
    assert!(reading[0].starts_with("db-snapshot"), "{reading:?}");
    assert_eq!(reading, [&reading[0]; 3].map(String::clone));
    assert_ne!(
        before, reading[0],
        "work that has asked nothing stays on its worker"
    );
}

/// More tasks than there are threads to read each wait, between two reads, for a write that only the last of them makes.
#[tokio::test]
async fn a_task_that_waits_holds_no_thread() {
    let world = World::new();
    let db = world.open();
    db.write(|tx| {
        tx.execute_batch("CREATE TABLE said (word TEXT)")
            .map_err(DbError::from)
    })
    .await
    .unwrap();
    let life = Lifetime::near(db.clone());
    let (last, _) = tokio::sync::broadcast::channel::<()>(1);
    let mut read = Vec::new();
    for n in 0..=world::READERS {
        let (db, last) = (db.clone(), last.clone());
        let mut waits = last.subscribe();
        let (tell, told) = oneshot::channel();
        read.push(told);
        life.go("waits", async move {
            reading_thread(&db).await;
            if n == world::READERS {
                let say = "INSERT INTO said VALUES ('done')";
                let said = db.write(move |tx| tx.execute(say, []).map_err(DbError::from));
                said.await.unwrap();
                last.send(()).unwrap();
            }
            waits.recv().await.unwrap();
            let word = "SELECT word FROM said";
            let word = db.read(move |tx| {
                tx.query_row(word, [], |row| row.get::<_, String>(0))
                    .map_err(DbError::from)
            });
            tell.send(word.await.unwrap()).unwrap();
        });
    }
    for told in read {
        assert_eq!(soon("every task", told).await.unwrap(), "done");
    }
}

/// As many tasks as there are threads for snapshots each keep the one they are on.
#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn slow_tasks_never_stop_the_reads() {
    let world = World::new();
    let db = world.open();
    let life = Lifetime::near(db.clone());
    let mut ends = Vec::new();
    for _ in 0..world::READERS {
        let (end, ended) = std::sync::mpsc::channel::<()>();
        ends.push(end);
        let (tell, slow) = oneshot::channel();
        let db = db.clone();
        life.go("slow", async move {
            let here = reading_thread(&db).await;
            tell.send(here).unwrap();
            let _ = ended.recv();
        });
        let here = soon("a slow task", slow).await.unwrap();
        assert!(here.starts_with("db-snapshot"), "{here}");
    }
    let named = soon("a read beside them", reading_thread(&db)).await;
    assert!(named.starts_with("db-reader"), "{named}");
    let (tell, told) = oneshot::channel();
    life.go("late", async move {
        tell.send(reading_thread(&db).await).unwrap();
    });
    let named = soon("the read of one more task", told).await.unwrap();
    assert!(named.starts_with("db-reader"), "{named}");
}

/// Such a set polls only those of its futures that were woken.
#[tokio::test]
async fn a_set_of_futures_that_read_ends() {
    let world = World::new();
    let db = world.open();
    let near = db.clone();
    let reads = db.near(async move {
        let reads: FuturesUnordered<_> = (0..3).map(|_| reading_thread(&near)).collect();
        reads.count().await
    });
    assert_eq!(soon("the reads", reads).await, 3);
}

#[tokio::test]
async fn work_near_a_closed_database_goes_on_and_is_refused_its_reads() {
    let world = World::new();
    let db = world.open();
    let near = db.clone();
    db.close().await;
    let refused = db.near(async move {
        let read = near.read(|_| Ok::<_, DbError>(())).await;
        read.unwrap_err().to_string()
    });
    assert_eq!(
        soon("the refusal", refused).await,
        "sql: database is closed"
    );
}
