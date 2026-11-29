//! Whether the daemon still answers on a connection. A connection that died without a close
//! says nothing, so the link asks: once the daemon has sent nothing for [`QUIET`], it sends a
//! WebSocket ping, and once [`DEADLINE`] passes after that with still nothing from the daemon,
//! the connection is lost. Any byte from the daemon answers, so a long message arriving slowly
//! keeps its connection, and a pong is only the answer an idle daemon gives.

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use crate::Clock;

/// How long the link lets the daemon say nothing before it asks. A cut link is noticed within
/// `QUIET + DEADLINE`: 5.1 to 9.4 s over six cuts of a real link, where the base build had not
/// noticed after 120 s. An idle app pings this often: over 300 s idle, a debug app spent 10 to
/// 20 ms of CPU against 0 to 10 ms before, and its daemon 70 to 100 ms against 60 to 70 ms, in
/// 10 ms ticks (seed s-mbmrx0).
pub const QUIET: Duration = Duration::from_secs(5);

/// How long a ping waits for any byte. Healthy round trips, 5 min at 5 Hz each, twice: at most
/// 4.1 ms to the home's own daemon over 3,000 pings, and at most 503 ms (p99 156 ms) from a Mac
/// through its relaying daemon to its home over 2,921 (seed s-mbmrx0). Ten times the slowest,
/// and past the 2 s round trip the chat plot models for a slow link.
pub const DEADLINE: Duration = Duration::from_secs(5);

/// What the link does when its liveness is due.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Check {
    Wait,
    Ping,
    Lost,
}

#[derive(Default)]
pub(crate) struct Liveness {
    asked_at: Option<Duration>,
}

impl Liveness {
    /// When the link next acts, given that the daemon was last heard at `heard`.
    pub(crate) fn due(&self, heard: Duration) -> Duration {
        match self.waiting(heard) {
            Some(asked) => asked + DEADLINE,
            None => heard + QUIET,
        }
    }

    pub(crate) fn check(&mut self, heard: Duration, now: Duration) -> Check {
        if now < self.due(heard) {
            return Check::Wait;
        }
        if self.waiting(heard).is_some() {
            return Check::Lost;
        }
        self.asked_at = Some(now);
        Check::Ping
    }

    /// Asks at once, as after the system reports a network change, unless a ping already waits
    /// for its answer. Whether to send a ping.
    pub(crate) fn ask_now(&mut self, heard: Duration, now: Duration) -> bool {
        if self.waiting(heard).is_some() {
            return false;
        }
        self.asked_at = Some(now);
        true
    }

    fn waiting(&self, heard: Duration) -> Option<Duration> {
        self.asked_at.filter(|asked| heard < *asked)
    }
}

/// The socket under a connection, noting on the link's clock when it last read a byte.
pub(crate) struct Heard<S> {
    inner: S,
    clock: Clock,
    at: Arc<AtomicU64>,
}

impl<S> Heard<S> {
    pub(crate) fn new(inner: S, clock: Clock) -> Heard<S> {
        let at = Arc::new(AtomicU64::new(nanos(clock.now())));
        Heard { inner, clock, at }
    }

    /// When the socket last read a byte, for as long as the socket lives.
    pub(crate) fn last(&self) -> LastHeard {
        LastHeard(self.at.clone())
    }
}

pub(crate) struct LastHeard(Arc<AtomicU64>);

impl LastHeard {
    pub(crate) fn at(&self) -> Duration {
        Duration::from_nanos(self.0.load(Ordering::Relaxed))
    }
}

fn nanos(at: Duration) -> u64 {
    u64::try_from(at.as_nanos()).unwrap_or(u64::MAX)
}

impl<S: AsyncRead + Unpin> AsyncRead for Heard<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let before = buf.filled().len();
        let read = Pin::new(&mut self.inner).poll_read(cx, buf);
        if buf.filled().len() > before {
            self.at.store(nanos(self.clock.now()), Ordering::Relaxed);
        }
        read
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Heard<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}
