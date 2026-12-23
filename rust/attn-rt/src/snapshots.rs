use std::collections::VecDeque;
use std::sync::Arc;

use parking_lot::Mutex;

use crate::BoxFuture;

type Push = Arc<dyn Fn() -> BoxFuture<()> + Send + Sync>;

/// Whole states to send to the app, such as the list of sessions. Each is sent once after a piece of work, however often
/// the work asked for it, and one at a time, so an older state never overtakes a newer one.
#[derive(Default)]
pub struct Snapshots(Mutex<Pending>);

#[derive(Default)]
struct Pending {
    depth: usize,
    sending: bool,
    queued: VecDeque<(String, Push)>,
}

impl Pending {
    fn position(&self, key: &str) -> Option<usize> {
        self.queued.iter().position(|(queued, _)| queued == key)
    }
}

struct Coalescing<'a>(&'a Snapshots);

impl Drop for Coalescing<'_> {
    fn drop(&mut self) {
        self.0.0.lock().depth -= 1;
    }
}

/// Puts what was not sent back in front when the sender is dropped, for the next sender.
struct Sending<'a> {
    snapshots: &'a Snapshots,
    claimed: VecDeque<(String, Push)>,
}

impl Drop for Sending<'_> {
    fn drop(&mut self) {
        let mut pending = self.snapshots.0.lock();
        pending.sending = false;
        while let Some((key, send)) = self.claimed.pop_back() {
            if pending.position(&key).is_none() {
                pending.queued.push_front((key, send));
            }
        }
    }
}

impl Snapshots {
    /// Go defers the send past any return. An async block cannot be deferred, so the work is passed in.
    pub async fn coalesce<T>(&self, work: impl Future<Output = T>) -> T {
        self.0.lock().depth += 1;
        let coalescing = Coalescing(self);
        let done = work.await;
        drop(coalescing);
        self.send_pending().await;
        done
    }

    /// Sends at once, or at the end of the work that is being coalesced.
    pub async fn send<F: Future<Output = ()> + Send + 'static>(
        &self,
        key: &str,
        send: impl Fn() -> F + Send + Sync + 'static,
    ) {
        let send: Push = Arc::new(move || Box::pin(send()));
        {
            let mut pending = self.0.lock();
            match pending.position(key) {
                Some(at) => pending.queued[at].1 = send,
                None => pending.queued.push_back((key.into(), send)),
            }
        }
        self.send_pending().await;
    }

    fn claim(&self) -> Option<Sending<'_>> {
        let mut pending = self.0.lock();
        if pending.sending || pending.depth > 0 || pending.queued.is_empty() {
            return None;
        }
        pending.sending = true;
        Some(Sending {
            snapshots: self,
            claimed: std::mem::take(&mut pending.queued),
        })
    }

    async fn send_pending(&self) {
        while let Some(mut sending) = self.claim() {
            while let Some((_, send)) = sending.claimed.front() {
                let send = send.clone();
                send().await;
                sending.claimed.pop_front();
            }
        }
    }
}
