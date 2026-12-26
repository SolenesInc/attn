//! A way between two machines, in memory, that carries so many bytes a second and takes so long to cross.

use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll, ready};
use std::time::Duration;

use attn_links::bridge::Raw;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::mpsc;
use tokio::time::{Instant, Sleep, sleep_until};

#[derive(Clone)]
pub struct Way {
    rate: Arc<AtomicU64>,
    one_way: Arc<AtomicU64>,
    batch: Option<Duration>,
}

impl Way {
    pub fn new(bytes_a_second: f64, one_way: Duration) -> Way {
        let way = Way {
            rate: Arc::new(AtomicU64::new(bytes_a_second.to_bits())),
            one_way: Arc::default(),
            batch: None,
        };
        way.set_one_way(one_way);
        way
    }

    /// What is on the way arrives only at each end of such an interval.
    pub fn batched(self, every: Duration) -> Way {
        let batch = Some(every);
        Way { batch, ..self }
    }

    pub fn rate(&self) -> f64 {
        f64::from_bits(self.rate.load(Ordering::Relaxed))
    }

    pub fn set_rate(&self, bytes_a_second: f64) {
        self.rate.store(bytes_a_second.to_bits(), Ordering::Relaxed);
    }

    pub fn one_way(&self) -> Duration {
        Duration::from_nanos(self.one_way.load(Ordering::Relaxed))
    }

    pub fn set_one_way(&self, one_way: Duration) {
        let nanos = u64::try_from(one_way.as_nanos()).unwrap();
        self.one_way.store(nanos, Ordering::Relaxed);
    }

    pub fn ends(&self) -> (Raw, Raw) {
        let ((to_far, from_near), (to_near, from_far)) = (self.lane(), self.lane());
        let near = Raw::new(from_far, to_far, "far");
        (near, Raw::new(from_near, to_near, "near"))
    }

    fn lane(&self) -> (Sends, Receives) {
        let (carries, arrives) = mpsc::unbounded_channel();
        let now = Instant::now();
        let sends = Sends {
            way: self.clone(),
            carries: Some(carries),
            busy_until: now,
            origin: now,
        };
        let arriving = None;
        (sends, Receives { arrives, arriving })
    }
}

struct Sends {
    way: Way,
    carries: Option<mpsc::UnboundedSender<(Instant, Vec<u8>)>>,
    busy_until: Instant,
    origin: Instant,
}

impl AsyncWrite for Sends {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _: &mut Context,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        let takes = Duration::from_secs_f64(data.len() as f64 / self.way.rate());
        self.busy_until = self.busy_until.max(Instant::now()) + takes;
        let mut due = self.busy_until + self.way.one_way();
        if let Some(batch) = self.way.batch {
            let batches = (due - self.origin).as_nanos().div_ceil(batch.as_nanos());
            due = self.origin + batch * u32::try_from(batches).unwrap();
        }
        let sent = self
            .carries
            .as_ref()
            .map(|to| to.send((due, data.to_vec())));
        Poll::Ready(match sent {
            Some(Ok(())) => Ok(data.len()),
            _ => Err(io::ErrorKind::BrokenPipe.into()),
        })
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, _: &mut Context) -> Poll<io::Result<()>> {
        self.carries = None;
        Poll::Ready(Ok(()))
    }
}

struct Receives {
    arrives: mpsc::UnboundedReceiver<(Instant, Vec<u8>)>,
    arriving: Option<(Pin<Box<Sleep>>, Vec<u8>)>,
}

impl AsyncRead for Receives {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context,
        to: &mut ReadBuf,
    ) -> Poll<io::Result<()>> {
        if self.arriving.is_none() {
            let Some((due, data)) = ready!(self.arrives.poll_recv(cx)) else {
                return Poll::Ready(Ok(()));
            };
            self.arriving = Some((Box::pin(sleep_until(due)), data));
        }
        let (due, data) = self.arriving.as_mut().unwrap();
        ready!(due.as_mut().poll(cx));
        let rest = data.split_off(data.len().min(to.remaining()));
        to.put_slice(data);
        *data = rest;
        if data.is_empty() {
            self.arriving = None;
        }
        Poll::Ready(Ok(()))
    }
}
