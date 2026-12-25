//! One bridge for as long as it is the one in use, and the work that runs because of it.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use attn_links::bridge::{Conn, NewChannel, RejectReason};
use attn_rt::{CancelCtx, CancelGuard, Lifetime};
use parking_lot::Mutex;
use tokio::sync::watch;

pub struct BridgeSession {
    life: Lifetime,
    conn: Conn,
    host: String,
    parent: CancelCtx,
    ctx: CancelCtx,
    cancel: CancelGuard,
    closed: Mutex<bool>,
    started: watch::Sender<usize>,
    recovered: AtomicBool,
}

/// One piece of work that a close waits for. It counts until it is dropped, also when it never ran.
struct Started(Arc<BridgeSession>);

impl Drop for Started {
    fn drop(&mut self) {
        self.0.started.send_modify(|running| *running -= 1);
    }
}

impl BridgeSession {
    /// Ends with the bridge and with `parent`. `host` is the outpost at the other end, and empty when that is the home.
    pub fn new(life: &Lifetime, parent: &CancelCtx, conn: Conn, host: &str) -> Arc<BridgeSession> {
        let (ctx, cancel) = conn.ctx().with_cancel();
        let session = Arc::new(BridgeSession {
            life: life.clone(),
            conn,
            host: host.into(),
            parent: parent.clone(),
            ctx: ctx.clone(),
            cancel,
            closed: Mutex::new(false),
            started: watch::Sender::new(0),
            recovered: AtomicBool::new(false),
        });
        if parent.err().is_some() {
            session.cancel.cancel();
            return session;
        }
        let (parent, ends) = (parent.clone(), Arc::downgrade(&session));
        let watching = life.go("bridgeSessionParent", async move {
            tokio::select! {
                _ = parent.done() => if let Some(session) = ends.upgrade() {
                    session.cancel.cancel();
                },
                _ = ctx.done() => {}
            }
        });
        if !watching {
            session.cancel.cancel();
        }
        session
    }

    pub fn ctx(&self) -> &CancelCtx {
        &self.ctx
    }

    pub fn conn(&self) -> &Conn {
        &self.conn
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn active(&self) -> bool {
        self.ctx.err().is_none() && self.parent.err().is_none()
    }

    pub fn mark_recovered(&self) {
        self.recovered.store(true, Ordering::Release);
    }

    pub fn recovered(&self) -> bool {
        self.recovered.load(Ordering::Acquire)
    }

    /// Nothing starts any more, and what runs is told to end.
    pub fn cancel(&self) {
        *self.closed.lock() = true;
        self.cancel.cancel();
    }

    /// Returns once the bridge and everything that `start` began have ended. So nothing that `start` began may await it.
    pub async fn close(&self) {
        self.cancel();
        self.conn.close().await;
        let mut started = self.started.subscribe();
        let _ = started.wait_for(|running| *running == 0).await;
    }

    /// Runs work that a close waits for. False when the session or the daemon has ended, and the work is dropped.
    pub fn start<F: Future<Output = ()> + Send + 'static>(
        self: &Arc<Self>,
        name: &str,
        work: impl FnOnce(CancelCtx) -> F,
    ) -> bool {
        let started = {
            let closed = self.closed.lock();
            if *closed || !self.active() {
                return false;
            }
            self.started.send_modify(|running| *running += 1);
            Started(self.clone())
        };
        let work = work(self.ctx.clone());
        self.life.go(name, async move {
            work.await;
            drop(started);
        })
    }

    /// Answers a channel of the peer. A close does not wait for it.
    pub fn serve<F: Future<Output = ()> + Send + 'static>(
        self: &Arc<Self>,
        name: &str,
        incoming: NewChannel,
        answer: impl FnOnce(CancelCtx, NewChannel) -> F + Send + 'static,
    ) {
        let ended = *self.closed.lock() || !self.active();
        if ended {
            return reject(incoming, self.life.ended());
        }
        let session = self.clone();
        let asked = Arc::new(Mutex::new(Some(incoming)));
        let taken = asked.clone();
        let admitted = self.life.go(name, async move {
            let incoming = taken.lock().take();
            if let Some(incoming) = incoming {
                answer(session.ctx.clone(), incoming).await;
            }
        });
        if !admitted && let Some(incoming) = asked.lock().take() {
            reject(incoming, true);
        }
    }
}

/// Refuses a channel whose bridge is not in use, or whose daemon is `stopping`.
pub fn reject(incoming: NewChannel, stopping: bool) {
    if stopping {
        incoming.reject(RejectReason::ResourceShortage, "daemon is stopping");
    } else {
        incoming.reject(RejectReason::ConnectionFailed, "bridge session ended");
    }
}
