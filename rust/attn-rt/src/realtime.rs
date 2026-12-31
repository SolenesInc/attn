use std::future::Future;
use std::time::{Duration, Instant, SystemTime};

use tokio::time::{Instant as TokioInstant, Interval, error::Elapsed};

#[derive(Clone, Copy, Debug)]
pub struct Stopwatch(Instant);

impl Stopwatch {
    pub fn elapsed(&self) -> Duration {
        self.0.elapsed()
    }

    pub fn started(&self) -> Instant {
        self.0
    }
}

pub fn stopwatch() -> Stopwatch {
    #[expect(
        clippy::disallowed_methods,
        reason = "attn_rt::realtime owns monotonic timing for real I/O, processes, and logs"
    )]
    Stopwatch(Instant::now())
}

pub fn now() -> TokioInstant {
    #[expect(
        clippy::disallowed_methods,
        reason = "attn_rt::realtime owns real-clock monotonic instants for I/O and process deadlines"
    )]
    TokioInstant::now()
}

pub fn wall_now() -> SystemTime {
    #[expect(
        clippy::disallowed_methods,
        reason = "attn_rt::realtime owns real-clock wall time for CLI commands, files, logs, and external processes"
    )]
    SystemTime::now()
}

pub fn cli_now() -> SystemTime {
    wall_now()
}

pub async fn io_timeout<F: Future>(limit: Duration, work: F) -> Result<F::Output, Elapsed> {
    #[expect(
        clippy::disallowed_methods,
        reason = "attn_rt::realtime owns real-clock timeouts for sockets, processes, files, and locks"
    )]
    tokio::time::timeout(limit, work).await
}

pub async fn io_timeout_at<F: Future>(at: TokioInstant, work: F) -> Result<F::Output, Elapsed> {
    #[expect(
        clippy::disallowed_methods,
        reason = "attn_rt::realtime owns real-clock deadline timeouts for sockets, processes, files, and locks"
    )]
    tokio::time::timeout_at(at, work).await
}

pub async fn io_sleep(duration: Duration) {
    #[expect(
        clippy::disallowed_methods,
        reason = "attn_rt::realtime owns real-clock sleeps for socket, process, file, and lock retries"
    )]
    tokio::time::sleep(duration).await;
}

pub async fn io_sleep_until(at: TokioInstant) {
    #[expect(
        clippy::disallowed_methods,
        reason = "attn_rt::realtime owns real-clock deadline waits for sockets, processes, files, and locks"
    )]
    tokio::time::sleep_until(at).await;
}

pub fn io_interval(period: Duration) -> Interval {
    #[expect(
        clippy::disallowed_methods,
        reason = "attn_rt::realtime owns real-clock intervals for socket keepalives and standalone probes"
    )]
    tokio::time::interval(period)
}

pub fn io_interval_at(start: TokioInstant, period: Duration) -> Interval {
    #[expect(
        clippy::disallowed_methods,
        reason = "attn_rt::realtime owns real-clock intervals for socket keepalives and standalone probes"
    )]
    tokio::time::interval_at(start, period)
}

pub async fn poll_until<T, F, Fut>(limit: Duration, interval: Duration, mut check: F) -> Option<T>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Option<T>>,
{
    let deadline = now() + limit;
    loop {
        if let Some(found) = check().await {
            return Some(found);
        }
        let current = now();
        if current >= deadline {
            return None;
        }
        io_sleep(interval.min(deadline - current)).await;
    }
}
