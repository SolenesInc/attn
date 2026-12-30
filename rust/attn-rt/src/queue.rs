use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, mpsc};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    Stream,
    Control,
}

#[derive(Debug, PartialEq, Eq)]
#[must_use = "a full or closed queue did not take the message"]
pub enum Offer {
    Queued,
    Full,
    Closed,
}

struct Queued<M> {
    message: M,
    lane: Lane,
    slot: OwnedSemaphorePermit,
}

struct Lanes {
    stream: Arc<Semaphore>,
    control: Arc<Semaphore>,
    control_slots: usize,
    backlog: usize,
    room: Notify,
}

pub struct ClientQueue<M> {
    lanes: Arc<Lanes>,
    send: Mutex<Option<mpsc::Sender<Queued<M>>>>,
}

pub struct Outbox<M> {
    lanes: Arc<Lanes>,
    recv: mpsc::Receiver<Queued<M>>,
}

impl<M> ClientQueue<M> {
    pub fn new(
        stream_slots: usize,
        control_slots: usize,
        backlog: usize,
    ) -> (ClientQueue<M>, Outbox<M>) {
        let (send, recv) = mpsc::channel(stream_slots + control_slots);
        let lanes = Arc::new(Lanes {
            stream: Arc::new(Semaphore::new(stream_slots)),
            control: Arc::new(Semaphore::new(control_slots)),
            control_slots,
            backlog,
            room: Notify::new(),
        });
        (
            ClientQueue {
                lanes: lanes.clone(),
                send: Mutex::new(Some(send)),
            },
            Outbox { lanes, recv },
        )
    }

    pub fn offer(&self, message: M) -> Offer {
        match self.lanes.control.clone().try_acquire_owned() {
            Ok(slot) => self.push(message, Lane::Control, slot),
            Err(_) if self.closed() => Offer::Closed,
            Err(_) => Offer::Full,
        }
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "it limits a client that does not read its socket"
    )]
    #[must_use = "false means the message did not enter the stream"]
    pub async fn send_stream(&self, message: M, wait: Duration) -> bool {
        match tokio::time::timeout(wait, self.lanes.stream.clone().acquire_owned()).await {
            Ok(Ok(slot)) => self.push(message, Lane::Stream, slot) == Offer::Queued,
            _ => false,
        }
    }

    fn push(&self, message: M, lane: Lane, slot: OwnedSemaphorePermit) -> Offer {
        let send = self.send.lock();
        let Some(send) = send.as_ref() else {
            return Offer::Closed;
        };
        match send.try_send(Queued {
            message,
            lane,
            slot,
        }) {
            Ok(()) => Offer::Queued,
            Err(mpsc::error::TrySendError::Closed(_)) => Offer::Closed,
            Err(mpsc::error::TrySendError::Full(_)) => Offer::Full,
        }
    }

    pub fn control_queued(&self) -> usize {
        self.lanes.control_slots - self.lanes.control.available_permits()
    }

    pub fn len(&self) -> usize {
        self.send
            .lock()
            .as_ref()
            .map_or(0, |send| send.max_capacity() - send.capacity())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Waits on a Notify and never on the semaphore: a waiting acquire_many takes each slot that frees, so offer would
    /// find the lane full and the client would be dropped as too slow.
    pub async fn await_control_room(&self, gone: &CancellationToken) {
        loop {
            let room = self.lanes.room.notified();
            tokio::pin!(room);
            room.as_mut().enable();
            if self.control_queued() <= self.lanes.backlog {
                return;
            }
            tokio::select! {
                () = room => {}
                () = gone.cancelled() => return,
            }
        }
    }

    pub fn close(&self) -> bool {
        self.send.lock().take().is_some()
    }

    pub fn closed(&self) -> bool {
        self.send.lock().is_none()
    }
}

impl<M> Outbox<M> {
    pub async fn recv(&mut self) -> Option<M> {
        let Queued {
            message,
            lane,
            slot,
        } = self.recv.recv().await?;
        drop(slot);
        if lane == Lane::Control
            && self.lanes.control_slots - self.lanes.control.available_permits()
                <= self.lanes.backlog
        {
            self.lanes.room.notify_waiters();
        }
        Some(message)
    }
}
