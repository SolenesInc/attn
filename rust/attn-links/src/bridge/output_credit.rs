use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use attn_rt::Lifetime;
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::error::{Error, Kind};
use super::output_path::{FlowId, OutputPath, Sent};
use super::transport::Channel;

pub(super) const TERMINAL_OUTPUT_CREDIT: i64 = 1024 << 10;
const BRIDGE_OUTPUT_CREDIT: i64 = 1408 << 10;
pub(super) const OUTPUT_CHUNK_BYTES: usize = 32 << 10;

/// Shares a bridge between everything that sends in bulk: how much each may have on the way, who goes next, and how fast.
#[derive(Clone)]
pub(super) struct OutputCredit {
    changes: mpsc::UnboundedSender<Change>,
    flows: Arc<AtomicU64>,
}

/// One sender's account. Dropping it gives back what the peer has not reported read.
pub(super) struct Flow {
    id: FlowId,
    window: i64,
    bulk: bool,
    credit: OutputCredit,
}

enum Change {
    Reserve(Reservation),
    Returned { flow: FlowId, bytes: i64 },
    NotTaken { flow: FlowId, charge: i64 },
    Closed(FlowId),
}

struct Reservation {
    flow: FlowId,
    window: i64,
    bulk: bool,
    bytes: i64,
    charge: bool,
    finish: u64,
    ready: oneshot::Sender<Grant>,
    credit: OutputCredit,
}

/// A turn on the way to the one who asked for it. Dropped on the way, it gives its charge back.
struct Grant {
    credit: Option<OutputCredit>,
    flow: FlowId,
    charge: i64,
}

impl Drop for Grant {
    fn drop(&mut self) {
        if let Some(credit) = self.credit.take() {
            let (flow, charge) = (self.flow, self.charge);
            let _ = credit.changes.send(Change::NotTaken { flow, charge });
        }
    }
}

impl Drop for Flow {
    fn drop(&mut self) {
        self.close();
    }
}

pub(super) fn ended() -> Error {
    Error::of(Kind::Canceled, "context canceled")
}

impl OutputCredit {
    pub fn start(life: &Lifetime, done: CancellationToken) -> OutputCredit {
        let (changes, received) = mpsc::unbounded_channel();
        life.go("bridgeOutputCredit", async move {
            tokio::select! {
                () = done.cancelled() => {}
                () = Scheduler::new(received).run() => {}
            }
        });
        OutputCredit {
            changes,
            flows: Arc::default(),
        }
    }

    pub fn terminal(&self) -> Flow {
        self.flow(TERMINAL_OUTPUT_CREDIT, false)
    }

    pub fn bulk(&self, window: i64) -> Flow {
        self.flow(window, true)
    }

    fn flow(&self, window: i64, bulk: bool) -> Flow {
        Flow {
            id: self.flows.fetch_add(1, Ordering::Relaxed),
            window,
            bulk,
            credit: self.clone(),
        }
    }
}

impl Flow {
    /// Waits until the peer may be sent that many bytes. None waits until it has reported all of them read.
    pub async fn reserve(&self, bytes: usize) -> Result<(), Error> {
        self.submit(bytes, true).await
    }

    /// Writes what was reserved, in chunks between which other flows have their turn.
    pub async fn write(&self, data: &[u8], to: &Channel) -> Result<(), Error> {
        for chunk in data.chunks(OUTPUT_CHUNK_BYTES) {
            self.submit(chunk.len(), false).await?;
            to.write(chunk).await?;
        }
        Ok(())
    }

    /// Gives back what the peer has not reported read, and will not any more.
    pub fn close(&self) {
        let _ = self.credit.changes.send(Change::Closed(self.id));
    }

    pub fn returned(&self, bytes: i64) {
        let flow = self.id;
        let _ = self.credit.changes.send(Change::Returned { flow, bytes });
    }

    async fn submit(&self, bytes: usize, charge: bool) -> Result<(), Error> {
        let (ready, granted) = oneshot::channel();
        let asked = Change::Reserve(Reservation {
            flow: self.id,
            window: self.window,
            bulk: self.bulk,
            bytes: i64::try_from(bytes).unwrap_or(i64::MAX),
            charge,
            finish: 0,
            ready,
            credit: self.credit.clone(),
        });
        if self.credit.changes.send(asked).is_err() {
            return Err(ended());
        }
        let mut grant = granted.await.map_err(|_| ended())?;
        grant.credit = None;
        Ok(())
    }
}

#[derive(Default)]
struct Account {
    served: u64,
    outstanding: i64,
    pending: usize,
    sent: Sent,
}

struct Scheduler {
    changes: mpsc::UnboundedReceiver<Change>,
    started: Instant,
    available: i64,
    path: OutputPath,
    accounts: HashMap<FlowId, Account>,
    /// Until then the way counts as busy with what closed flows left unread.
    left_until: i64,
    waiting: Vec<Reservation>,
}

enum Next {
    Grant(usize),
    After(Duration),
    Idle,
}

impl Scheduler {
    #[expect(clippy::disallowed_methods, reason = "it paces output over a socket")]
    fn new(changes: mpsc::UnboundedReceiver<Change>) -> Scheduler {
        Scheduler {
            changes,
            started: Instant::now(),
            available: BRIDGE_OUTPUT_CREDIT,
            path: OutputPath::default(),
            accounts: HashMap::new(),
            left_until: 0,
            waiting: Vec::new(),
        }
    }

    fn now(&self) -> i64 {
        i64::try_from(self.started.elapsed().as_nanos()).unwrap_or(i64::MAX)
    }

    #[expect(clippy::disallowed_methods, reason = "it paces output over a socket")]
    async fn run(mut self) {
        let mut paced: Option<Instant> = None;
        loop {
            let pause = async {
                match paced {
                    Some(at) => tokio::time::sleep_until(at).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                change = self.changes.recv() => match change {
                    Some(change) => self.apply(change),
                    None => return,
                },
                () = pause => paced = None,
            }
            loop {
                while let Ok(change) = self.changes.try_recv() {
                    self.apply(change);
                }
                match self.choose() {
                    Next::Grant(at) => self.grant(at),
                    Next::After(wait) => {
                        paced = Some(Instant::now() + wait);
                        break;
                    }
                    Next::Idle => break,
                }
            }
        }
    }

    fn apply(&mut self, change: Change) {
        match change {
            Change::Reserve(mut asked) => {
                let busy = self.accounts.values();
                let busy = busy.filter(|account| account.outstanding > 0 || account.pending > 0);
                let base = busy.map(|account| account.served).min().unwrap_or(0);
                let account = self.accounts.entry(asked.flow).or_default();
                asked.finish = account.served.max(base) + asked.bytes.unsigned_abs();
                account.pending += 1;
                self.waiting.push(asked);
            }
            Change::Returned { flow, bytes } => {
                let now = self.now();
                let Some(account) = self.accounts.get_mut(&flow) else {
                    return;
                };
                if bytes <= 0 || bytes > account.outstanding {
                    return;
                }
                let outstanding = account.outstanding;
                self.path
                    .returned(flow, &mut account.sent, outstanding, bytes, now);
                account.outstanding -= bytes;
                self.available += bytes;
                if account.outstanding == 0 && self.path.learning == Some(flow) {
                    self.path = OutputPath::default();
                }
            }
            Change::NotTaken { flow, charge } => {
                if let Some(account) = self.accounts.get_mut(&flow) {
                    self.available += charge;
                    account.outstanding -= charge;
                }
            }
            Change::Closed(flow) => {
                if let Some(account) = self.accounts.remove(&flow) {
                    self.available += account.outstanding;
                    if !account.sent.is_empty() {
                        self.left_until = self.left_until.max(self.path.next);
                    }
                    if self.path.learning == Some(flow) {
                        self.path = OutputPath::default();
                    }
                }
            }
        }
    }

    fn choose(&mut self) -> Next {
        let accounts = &mut self.accounts;
        self.waiting.retain(|asked| {
            let Some(account) = accounts.get_mut(&asked.flow) else {
                return false;
            };
            let gone = asked.ready.is_closed();
            account.pending -= usize::from(gone);
            !gone
        });
        let now = self.now();
        let early = self.path.next - now;
        let held_back = self.path.rate > 0.0 && early > 0 && !self.way_is_empty(now);
        let mut resume = false;
        let mut selected: Option<usize> = None;
        for (at, asked) in self.waiting.iter().enumerate() {
            let outstanding = self.accounts[&asked.flow].outstanding;
            if asked.charge {
                let full = outstanding >= asked.window || self.available <= 0;
                let waits = if asked.bytes > 0 {
                    full
                } else {
                    outstanding > 0
                };
                if waits {
                    continue;
                }
            } else if held_back {
                resume = true;
                continue;
            }
            let order = |asked: &Reservation| (asked.bulk, asked.finish);
            if selected.is_none_or(|best| order(asked) < order(&self.waiting[best])) {
                selected = Some(at);
            }
        }
        match selected {
            Some(at) => Next::Grant(at),
            None if resume => Next::After(Duration::from_nanos(early.unsigned_abs())),
            None => Next::Idle,
        }
    }

    /// Nothing written is still on the way.
    fn way_is_empty(&self, now: i64) -> bool {
        let mut accounts = self.accounts.values();
        self.left_until <= now && accounts.all(|account| account.sent.is_empty())
    }

    fn grant(&mut self, at: usize) {
        let asked = self.waiting.remove(at);
        let now = self.now();
        if !asked.charge && self.way_is_empty(now) {
            self.path.next = self.path.next.min(now);
        }
        let Some(account) = self.accounts.get_mut(&asked.flow) else {
            return;
        };
        let charge = if asked.charge { asked.bytes } else { 0 };
        account.pending -= 1;
        self.available -= charge;
        account.outstanding += charge;
        account.served = asked.finish;
        if !asked.charge {
            self.path.sent(&mut account.sent, asked.bytes, now);
        }
        let grant = Grant {
            credit: Some(asked.credit),
            flow: asked.flow,
            charge,
        };
        if let Err(mut grant) = asked.ready.send(grant) {
            grant.credit = None;
            self.available += charge;
            account.outstanding -= charge;
        }
    }
}
