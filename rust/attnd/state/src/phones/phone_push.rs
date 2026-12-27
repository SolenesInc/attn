use attn_rt::CancelCtx;
use attn_rt::bus::Event;
use tokio::sync::{Notify, mpsc, oneshot};

/// Hands what the event log tells to the task that pushes, and waits until it is done with it.
pub struct PhonePushes {
    pub facts: mpsc::Sender<PushFact>,
    pub hold_changed: Notify,
}

pub struct PushFact {
    pub ctx: CancelCtx,
    pub event: Event,
    pub handled: oneshot::Sender<Result<(), String>>,
}
