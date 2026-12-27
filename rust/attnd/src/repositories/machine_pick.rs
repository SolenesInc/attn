use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use attn_foundation::command::HandlerError;
use attn_git::git::Identity;
use attn_git::machine_pick::{count_in_flight, pick_machine};
use attn_git::repository_places::{FoundRepository, Scans};
use attn_protocol::{MachineReading, RepositoryScan};
use attn_rt::{BoxFuture, CancelCtx, pausepoint};
use tokio::sync::mpsc;

use super::repository_places::pin_of;
use crate::daemon::Daemon;
use crate::delegation::delegation_routing::StartReservation;
use crate::machines::awaited::{HERE, REACHABLE, answered_point};

/// How long a routed start waits for the machines' readings and clone scans before it picks among those that answered.
/// Go's own number. Measured 2026-12-05, a home on oma with outposts ai-sandbox and attn-linux: spawn_session to the
/// stored session took 32-82 ms over 14 runs with every machine answering, and 1.01-1.04 s with one stalled.
pub const ROUTED_PICK_WITHIN: Duration = Duration::from_secs(1);

pub const ROUTED_PICK_TIMER: &str = "routed-pick";

pub type Answers<T> = HashMap<String, Result<T, String>>;

/// What every machine within reach was asked at once.
pub struct Asked<T> {
    pending: usize,
    replies: mpsc::UnboundedReceiver<(String, Result<T, String>)>,
}

impl<T> Asked<T> {
    /// The answers of the machines that did so before the context ended.
    pub async fn answers(mut self, ctx: &CancelCtx) -> Answers<T> {
        let mut answers = Answers::new();
        for _ in 0..self.pending {
            tokio::select! {
                biased;
                Some((host, answer)) = self.replies.recv() => {
                    answers.insert(host, answer);
                }
                _ = ctx.done() => break,
                else => break,
            }
        }
        answers
    }
}

pub fn within_reach(reading: &MachineReading) -> bool {
    [HERE, REACHABLE].contains(&&reading.reach[..])
}

impl Daemon {
    pub fn ask_machines<T: Send + 'static, F>(
        &self,
        readings: &[MachineReading],
        name: &'static str,
        ask: impl Fn(String) -> F,
    ) -> Asked<T>
    where
        F: Future<Output = Result<T, String>> + Send + 'static,
    {
        let (reply, replies) = mpsc::unbounded_channel();
        let mut pending = 0;
        for reading in readings.iter().filter(|reading| within_reach(reading)) {
            let (host, answered) = (reading.id.clone(), answered_point(name, reading));
            let (asking, reply) = (ask(host.clone()), reply.clone());
            let started = self.life.go(name, async move {
                let answer = asking.await;
                let _ = reply.send((host, answer));
                pausepoint::at(&answered).await;
            });
            pending += usize::from(started);
        }
        Asked { pending, replies }
    }

    /// The clones of the machines that listed them before the context ended, and the ids of those that still do.
    pub async fn scan_answering(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        readings: &[MachineReading],
    ) -> (Answers<RepositoryScan>, Vec<String>) {
        let asked = self.ask_machines(readings, "repositoryScan", |host| {
            let (d, ctx) = (self.clone(), ctx.clone());
            async move { d.scan_machine(&ctx, &host).await }
        });
        let mut answers = asked.answers(ctx).await;
        if let Some(ended) = ctx.err().map(|err| err.to_string()) {
            answers.retain(|_, answer| answer.as_ref().err() != Some(&ended));
        }
        let listing = readings.iter().filter(|reading| within_reach(reading));
        let listing = listing.filter(|reading| !answers.contains_key(&reading.id));
        let listing = listing.map(|reading| reading.id.clone()).collect();
        (answers, listing)
    }
}

/// Asks a machine whether it can start the agent.
pub type AskOffer<'a> =
    &'a (dyn Fn(CancelCtx, String) -> BoxFuture<Result<(), String>> + Send + Sync);

/// The machine that a start by repository goes to.
pub struct RoutedPick {
    pub host: String,
    pub found: FoundRepository,
    pub reason: String,
    /// None when there was nothing to choose.
    pub reservation: Option<StartReservation>,
}

impl Daemon {
    /// Picks the machine for a start in the repository: the one it is pinned to, else the least busy one of the pool.
    /// `pool` is None for all machines, and `offers` is None when any machine can start the agent.
    pub async fn route_repository(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &Identity,
        offers: Option<AskOffer<'_>>,
        pool: Option<&[String]>,
        tie_to: &str,
    ) -> Result<RoutedPick, HandlerError> {
        let mut found = FoundRepository {
            identity: id.clone(),
            scans: Scans::new(),
        };
        let only = |host: String, reason: &str, found| RoutedPick {
            host,
            found,
            reason: reason.into(),
            reservation: None,
        };
        if let Some(pin) = pin_of(&self.store.repository_choices().await?, id) {
            return Ok(only(pin, "the repository is pinned there", found));
        }
        let mut readings = self.machine_readings().await?;
        if let Some(pool) = pool {
            readings.retain(|reading| pool.contains(&reading.id));
        }
        match &readings[..] {
            [] => return Err("the pool holds no machine".into()),
            [one] => {
                let host = one.id.clone();
                return Ok(only(host, "the only machine of its pool", found));
            }
            _ => {}
        }
        let answering = self.answering_within(ctx, ROUTED_PICK_TIMER, ROUTED_PICK_WITHIN);
        let ctx = &answering.ctx;
        let scanned = self.ask_machines(&readings, "repositoryScan", |host| {
            let (d, ctx) = (self.clone(), ctx.clone());
            async move { d.scan_machine(&ctx, &host).await }
        });
        let offered = offers.map(|offers| {
            self.ask_machines(&readings, "agentOffer", |host| offers(ctx.clone(), host))
        });
        self.answer_vitals(ctx, &mut readings, true).await;
        for (host, scan) in scanned.answers(ctx).await {
            if let Ok(scan) = scan {
                found.scans.insert(host, scan);
            }
        }
        let offered = match offered {
            Some(offered) => Some(offered.answers(ctx).await),
            None => None,
        };
        let picked = self.reserve_start(|in_flight| {
            count_in_flight(&mut readings, in_flight);
            pick_machine(&readings, &found, offered.as_ref(), tie_to)
        });
        let (reservation, reason) = picked.await?;
        Ok(RoutedPick {
            host: reservation.host.clone(),
            found,
            reason,
            reservation: Some(reservation),
        })
    }
}
