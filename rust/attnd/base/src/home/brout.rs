use std::time::{Duration, SystemTime};

use attn_links::bridge::Channel;
use attn_rt::{CancelCtx, Clock};
use brout::router::Attempt;
use brout::{decision, router};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

use attnd_macros::methods;
use attnd_state::home::brout::Brout;

// The slowest of 1,076 TypeSafe calls in the stop-classifier eval took 1.10 s (F4 on s-8jexwq).
pub const BROUT_REQUEST_BUDGET: Duration = Duration::from_secs(5);

pub const BROUT_REQUEST: &str = "brout_request";

const BROUT_ATTEMPT: &str = "brout_attempt";

const COPY_BUFFER: usize = 32 << 10;

pub struct BroutClock(pub Clock);

impl router::Clock for BroutClock {
    fn now(&self) -> SystemTime {
        self.0.now()
    }

    fn after(&self, limit: Duration) -> brout::BoxFuture<'static, ()> {
        let mut timer = self.0.new_timer(BROUT_ATTEMPT, limit);
        Box::pin(async move {
            timer.fired().await;
        })
    }
}

#[methods]
impl Brout {
    pub(super) fn loaded_secrets(&self) -> Option<Result<String, String>> {
        self.load.lock().secrets.clone()
    }
}

/// What a failed decision says: the last attempt's own words when it has some.
pub fn brout_error(err: &decision::Error, attempts: &[Attempt]) -> String {
    match attempts.last() {
        Some(last) if !last.error.is_empty() => last.error.clone(),
        _ => err.to_string(),
    }
}

/// Carries bytes both ways until both sides have ended, or `ctx` has.
pub async fn splice(ctx: &CancelCtx, conn: UnixStream, channel: Channel) {
    let (mut from_conn, mut to_conn) = conn.into_split();
    let there = async {
        let mut buffer = vec![0; COPY_BUFFER];
        while let Ok(count @ 1..) = from_conn.read(&mut buffer).await {
            if channel.write(&buffer[..count]).await.is_err() {
                break;
            }
        }
        channel.close_write();
    };
    let back = async {
        let mut buffer = vec![0; COPY_BUFFER];
        while let Ok(count @ 1..) = channel.read(&mut buffer).await {
            if to_conn.write_all(&buffer[..count]).await.is_err() {
                break;
            }
        }
        let _ = to_conn.shutdown().await;
    };
    let _ = ctx.wait(async { tokio::join!(there, back) }).await;
}
