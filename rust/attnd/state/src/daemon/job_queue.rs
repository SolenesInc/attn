use attn_machine::jobs::Runner;
use parking_lot::Mutex;
use tokio::sync::{mpsc, oneshot};

pub type Settled = Option<oneshot::Sender<()>>;

pub struct JobQueue {
    pub runner: Mutex<Option<Runner>>,
    pub changed: mpsc::Sender<Settled>,
    pub changes: Mutex<Option<mpsc::Receiver<Settled>>>,
}

impl Default for JobQueue {
    fn default() -> JobQueue {
        let (changed, changes) = mpsc::channel(1);
        JobQueue {
            runner: Mutex::default(),
            changed,
            changes: Mutex::new(Some(changes)),
        }
    }
}
