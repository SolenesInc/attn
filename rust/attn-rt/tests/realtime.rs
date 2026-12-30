use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use attn_rt::realtime;

#[tokio::test(start_paused = true)]
async fn io_timeout_returns_output_before_limit_and_elapsed_past_limit() {
    let fast = realtime::io_timeout(Duration::from_secs(1), async { 42 }).await;
    assert_eq!(fast.unwrap(), 42);

    let slow = realtime::io_timeout(Duration::from_millis(50), std::future::pending::<()>()).await;
    assert!(slow.is_err());
}

#[tokio::test(start_paused = true)]
async fn poll_until_returns_some_when_ready_and_none_when_deadline_passes() {
    let attempts = AtomicUsize::new(0);
    let found = realtime::poll_until(
        Duration::from_millis(100),
        Duration::from_millis(20),
        || {
            let n = attempts.fetch_add(1, Ordering::Relaxed) + 1;
            async move { (n == 3).then_some("ready") }
        },
    )
    .await;
    assert_eq!(found, Some("ready"));
    assert_eq!(attempts.load(Ordering::Relaxed), 3);

    let missed = AtomicUsize::new(0);
    let none = realtime::poll_until(Duration::from_millis(50), Duration::from_millis(20), || {
        missed.fetch_add(1, Ordering::Relaxed);
        async { Option::<()>::None }
    })
    .await;
    assert_eq!(none, None);
    assert!(missed.load(Ordering::Relaxed) >= 3);
}
