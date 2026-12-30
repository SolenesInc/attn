#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc as blocking};
use std::time::Duration;

use attn_rt::files::{self, OUTSIDE};
use tokio::sync::{mpsc, oneshot};

/// The threads and the looks belong to the process, so one test at a time has them.
static ALONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Healthy waits take milliseconds. It counts real time, so it also ends a wait of a runtime whose own time stands still.
async fn soon<T>(what: &str, wait: impl Future<Output = T>) -> T {
    let (late, stuck) = oneshot::channel();
    let (_waiting, ended) = blocking::channel::<()>();
    std::thread::spawn(move || {
        if ended.recv_timeout(Duration::from_secs(20)) == Err(blocking::RecvTimeoutError::Timeout) {
            let _ = late.send(());
        }
    });
    tokio::select! {
        biased;
        done = wait => done,
        Ok(()) = stuck => panic!("waited 20s for {what}"),
    }
}

/// A look at a disk that does not answer until the sender is dropped.
async fn hung_look() -> (blocking::Sender<()>, tokio::task::JoinHandle<()>) {
    let (answer, never) = blocking::channel::<()>();
    let (hanging, hangs) = oneshot::channel();
    let stuck = tokio::spawn(files::glance(move |_| {
        hanging.send(()).unwrap();
        never.recv().unwrap_err();
    }));
    soon("the look to hang", hangs).await.unwrap();
    (answer, stuck)
}

#[tokio::test(start_paused = true)]
async fn a_look_whose_caller_has_left_is_given_back_while_another_hangs() {
    let _alone = ALONE.lock().await;
    let (_no_time_passes, running) = blocking::channel::<()>();
    tokio::task::spawn_blocking(move || running.recv());
    let (answer, stuck) = hung_look().await;
    let held = Arc::new(());
    for _ in 0..10 {
        let holds = held.clone();
        let mut look = Box::pin(files::glance(move |_| drop(holds)));
        tokio::select! {
            biased;
            () = &mut look => panic!("it looked past a disk that hangs"),
            () = std::future::ready(()) => {}
        }
    }
    assert_eq!(Arc::strong_count(&held), 1);
    drop(answer);
    soon("the hung look", stuck).await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn only_the_first_look_behind_one_that_hangs_waits_for_another_thread() {
    let _alone = ALONE.lock().await;
    let (_no_time_passes, running) = blocking::channel::<()>();
    tokio::task::spawn_blocking(move || running.recv());
    let (answer, stuck) = hung_look().await;
    let mut first = Box::pin(files::glance(|_| "first"));
    tokio::select! {
        biased;
        _ = &mut first => panic!("it looked past a disk that hangs"),
        () = std::future::ready(()) => {}
    }
    tokio::time::advance(Duration::from_secs(1)).await;
    assert_eq!(soon("the first look", first).await, "first");
    for _ in 0..3 {
        assert_eq!(
            soon("a later look", files::glance(|_| "later")).await,
            "later"
        );
    }
    drop(answer);
    soon("the hung look", stuck).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clean_up_takes_a_thread_of_the_limit_and_nobody_waits_for_it() {
    let _alone = ALONE.lock().await;
    let (answer, answers) = blocking::channel::<()>();
    let answers = Arc::new(Mutex::new(answers));
    let hanging = Arc::new(AtomicUsize::new(0));
    let (started, mut starts) = mpsc::unbounded_channel();
    let stuck: Vec<_> = (0..OUTSIDE)
        .map(|_| {
            let (started, hanging, answers) = (started.clone(), hanging.clone(), answers.clone());
            tokio::spawn(files::outside(move |_| {
                hanging.fetch_add(1, Ordering::SeqCst);
                started.send(()).unwrap();
                let _ = answers.lock().unwrap().recv();
                hanging.fetch_sub(1, Ordering::SeqCst);
            }))
        })
        .collect();
    for _ in 0..OUTSIDE {
        soon("every thread to hang", starts.recv()).await.unwrap();
    }
    let (told, mut cleaned) = mpsc::unbounded_channel();
    for _ in 0..3 {
        let (told, hanging) = (told.clone(), hanging.clone());
        files::clean_up_outside(move |_| told.send(hanging.load(Ordering::SeqCst)).unwrap());
    }
    answer.send(()).unwrap();
    for _ in 0..3 {
        let hung = soon("a clean-up", cleaned.recv()).await.unwrap();
        assert_eq!(hung, OUTSIDE - 1);
    }
    drop(answer);
    for one in stuck {
        soon("a thread to end", one).await.unwrap();
    }
}
