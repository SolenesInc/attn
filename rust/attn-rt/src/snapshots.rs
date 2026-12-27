use std::collections::VecDeque;
use std::sync::Arc;

use parking_lot::Mutex;
use tokio::sync::oneshot;

use crate::BoxFuture;
use crate::lifetime::Lifetime;

type Push = Box<dyn FnOnce() -> BoxFuture<()> + Send>;

/// Whole states to send to the app, such as the list of sessions. Each is sent once after a piece of work, however often
/// the work asked for it, and one at a time, so an older state never overtakes a newer one.
///
/// A task of the lifetime sends them. Whoever asked only waits for it, so a caller that is dropped takes no state along.
pub struct Snapshots {
    life: Lifetime,
    pending: Arc<Mutex<Pending>>,
}

#[derive(Default)]
struct Pending {
    depth: usize,
    sending: bool,
    queued: VecDeque<(String, Push)>,
}

impl Pending {
    fn claim(&mut self) -> Option<VecDeque<(String, Push)>> {
        self.sending = self.depth == 0 && !self.queued.is_empty();
        self.sending.then(|| std::mem::take(&mut self.queued))
    }
}

/// The end of a piece of work, whether it finished or was dropped, begins the sending of what it asked for.
struct Coalescing<'a>(Option<&'a Snapshots>);

impl Coalescing<'_> {
    fn end(&mut self) -> Option<oneshot::Receiver<()>> {
        let snapshots = self.0.take()?;
        snapshots.pending.lock().depth -= 1;
        snapshots.begin_sending()
    }
}

impl Drop for Coalescing<'_> {
    fn drop(&mut self) {
        self.end();
    }
}

impl Snapshots {
    pub fn new(life: Lifetime) -> Snapshots {
        Snapshots {
            life,
            pending: Arc::default(),
        }
    }

    /// Go defers the send past any return. An async block cannot be deferred, so the work is passed in.
    pub async fn coalesce<T>(&self, work: impl Future<Output = T>) -> T {
        self.pending.lock().depth += 1;
        let mut coalescing = Coalescing(Some(self));
        let done = work.await;
        if let Some(sent) = coalescing.end() {
            let _ = sent.await;
        }
        done
    }

    /// Like `coalesce`, for work that the sending itself waits for, such as a listener of the bus: the sending begins after
    /// the work, and nobody here waits for it.
    pub async fn coalesce_unawaited<T>(&self, work: impl Future<Output = T>) -> T {
        self.pending.lock().depth += 1;
        let _begins_sending = Coalescing(Some(self));
        work.await
    }

    /// Sends at once, or at the end of the work that is being coalesced.
    pub async fn send<F: Future<Output = ()> + Send + 'static>(
        &self,
        key: &str,
        send: impl FnOnce() -> F + Send + 'static,
    ) {
        let send: Push = Box::new(move || Box::pin(send()));
        {
            let mut pending = self.pending.lock();
            match pending.queued.iter_mut().find(|(queued, _)| queued == key) {
                Some(queued) => queued.1 = send,
                None => pending.queued.push_back((key.into(), send)),
            }
        }
        if let Some(sent) = self.begin_sending() {
            let _ = sent.await;
        }
    }

    /// Answers when all is sent, or nothing when another caller began the sending: a state asked for while one is being
    /// sent would otherwise wait for itself.
    fn begin_sending(&self) -> Option<oneshot::Receiver<()>> {
        let mut claimed = {
            let mut pending = self.pending.lock();
            if pending.sending {
                return None;
            }
            pending.claim()?
        };
        let (done, sent) = oneshot::channel();
        let pending = self.pending.clone();
        self.life.go("sendSnapshots", async move {
            loop {
                for (_, send) in claimed {
                    send().await;
                }
                let Some(next) = pending.lock().claim() else {
                    break;
                };
                claimed = next;
            }
            let _ = done.send(());
        });
        Some(sent)
    }
}
