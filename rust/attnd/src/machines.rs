//! What runs on which machine, and the machines themselves.

pub mod app_relay;
pub mod awaited;
pub mod bridge_session;
pub mod bridge_socket;
pub mod forward;
pub mod machine_load;
pub mod machine_processes;
pub mod machine_ws;
pub mod machines_machine;
#[cfg(test)]
mod messages_tests;
mod outpost_connect_terminal;
mod outpost_copy;
mod outpost_recovery;
pub mod outpost_terminal;
pub mod outpost_update;
mod outpost_views;
pub mod outposts;
pub mod reverse_bridge;
pub mod ws_outposts;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use attn_foundation::command::{Caller, HandlerError, MachineLsArgs, Then};
use attn_foundation::setting::MACHINES_ENABLED;
use attn_links::bridge::STALL_AFTER;
use attn_machine::machinehealth;
use attn_machine::machinevitals::{Processes, Sampler};
use attn_protocol::{
    Command, MachineAgents, MachineReading, MachineVitals, MachineVitalsMessage,
    MachinesReadMessage, MachinesReadResultMessage, MachinesResult,
};
use attn_rt::clock::FuncTimer;
use attn_rt::golang::duration_string;
use attn_rt::golang::text::to_lower;
use attn_rt::receive::{Beside, From, PartError, Recovery, Rules, everyone};
use attn_rt::{CancelCtx, CancelGuard, Clock, CtxError, pausepoint};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::sync::mpsc;

use crate::daemon::{Daemon, Features, STOPPING};
use crate::pausepoints::MACHINE_ANSWERED;

pub const HERE: &str = "here";
const HEALTH_UNREACHABLE: &str = "unreachable";
const RECOVERABLE: &str = "recoverable";
const WORKING: &str = "working";

const ANSWER_WITHIN: Duration = STALL_AFTER;
const ANSWER_TIMER: &str = "machines-read";

/// What this feature keeps while the daemon runs.
pub struct Machines {
    /// The outposts of this home.
    pub outposts: outposts::Outposts,
    /// This machine as the outpost of a home.
    pub outpost: bridge_socket::Outpost,
    pub bridge_order: outpost_terminal::BridgeOrder,
    vitals: Sampler,
    processes: Processes,
    load: machine_load::Load,
}

impl Machines {
    pub fn new(clock: &Clock) -> Machines {
        Machines {
            outposts: Default::default(),
            outpost: Default::default(),
            bridge_order: Default::default(),
            vitals: Sampler::new(clock.clone()),
            processes: Processes::new(clock.clone()),
            load: machine_load::Load::new(clock),
        }
    }
}

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::machines_read,
        Beside,
        everyone("enrolled machines and vitals are home-wide"),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.catalog("machine ls", Daemon::run_machine_ls);
    app_relay::register(f);
    bridge_socket::register(f);
    forward::register(f);
    machine_load::register(f);
    machine_processes::register(f);
    machines_machine::register(f);
    outpost_connect_terminal::register(f);
    outpost_copy::register(f);
    outpost_recovery::register(f);
    outpost_terminal::register(f);
    outpost_update::register(f);
    outpost_views::register(f);
    outposts::register(f);
    reverse_bridge::register(f);
    ws_outposts::register(f);
}

/// Why a machine that is not within reach does not answer.
pub fn unanswered_reason(reach: &str) -> Option<&'static str> {
    match reach {
        outposts::REACH_CONNECTING => Some("the bridge is connecting"),
        outposts::UNREACHABLE => Some("the bridge is down"),
        _ => None,
    }
}

/// Ends a call to a machine that takes too long. Dropping it ends the call as well.
pub struct Answering {
    pub ctx: CancelCtx,
    _cancel: CancelGuard,
    _deadline: FuncTimer,
}

impl Daemon {
    async fn run_machine_ls(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        _: MachineLsArgs,
    ) -> Result<Then, HandlerError> {
        let machines = self
            .read_machines(&ctx, |profile| caller.sees(profile))
            .await?;
        Then::answer(&MachinesResult { machines })
    }

    async fn machines_read(self: Arc<Self>, from: From<Self>, m: MachinesReadMessage) {
        let mut answer = MachinesReadResultMessage {
            request_id: m.request_id,
            ..MachinesReadResultMessage::new()
        };
        match self.read_machines(self.life.ctx(), |_| true).await {
            Ok(machines) => (answer.success, answer.machines) = (true, machines),
            Err(err) => answer.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &answer);
    }

    async fn read_machines(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        sees: impl Fn(&str) -> bool,
    ) -> Result<Vec<MachineReading>, HandlerError> {
        if !self.on(&MACHINES_ENABLED) {
            return Err(MACHINES_ENABLED.refusal().into());
        }
        let mut readings = self.machine_readings(sees).await?;
        let answering = self.answering_within(ctx, ANSWER_TIMER, ANSWER_WITHIN);
        self.answer_vitals(&answering.ctx, &mut readings, false)
            .await;
        Ok(readings)
    }

    pub fn answering_within(&self, ctx: &CancelCtx, timer: &str, limit: Duration) -> Answering {
        let (ctx, cancel) = ctx.with_cancel();
        let ends = ctx.clone();
        let deadline = self.life.after_func(&self.clock, timer, limit, move || {
            let limit = duration_string(limit);
            ends.cancel_cause(CtxError::Cause(format!("did not answer within {limit}")));
            Box::pin(async {})
        });
        Answering {
            ctx,
            _cancel: cancel,
            _deadline: deadline,
        }
    }

    /// Asks each machine that can be reached for its vitals, and judges what came until `ctx` ended.
    pub async fn answer_vitals(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        readings: &mut [MachineReading],
        at_once: bool,
    ) {
        let (answered, mut answers) = mpsc::unbounded_channel();
        for (at, reading) in readings.iter_mut().enumerate() {
            if ![HERE, outposts::REACHABLE].contains(&&reading.reach[..]) {
                continue;
            }
            let (d, ctx, answered) = (self.clone(), ctx.clone(), answered.clone());
            let point = answered_point("machineVitals", reading);
            let asked = MachineVitalsMessage {
                host: reading.id.clone(),
                at_once: Some(at_once),
                ..MachineVitalsMessage::new()
            };
            let asks = self.life.go("machineVitals", async move {
                let vitals: Result<MachineVitals, PartError> = d.call(&ctx, asked).await;
                if ctx.err().is_none() {
                    let _ = answered.send((at, vitals));
                    pausepoint::at(&point).await;
                }
            });
            if !asks {
                reading.reason = Some(STOPPING.into());
            }
        }
        drop(answered);
        loop {
            let answer = tokio::select! {
                biased;
                answer = answers.recv() => answer,
                _ = ctx.done() => None,
            };
            let Some((at, vitals)) = answer else { break };
            match vitals {
                Ok(vitals) => readings[at].vitals = Some(vitals),
                Err(err) => readings[at].reason = Some(err.to_string()),
            }
        }
        for reading in readings {
            judge(reading, ctx);
        }
    }

    /// Runs the part of a command that a machine does, for as long as an answer may take.
    pub async fn call_machine<M, R>(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        message: M,
    ) -> Result<R, PartError>
    where
        M: Command + Serialize + Send + 'static,
        R: DeserializeOwned + Send + 'static,
    {
        let answering = self.answering_within(ctx, ANSWER_TIMER, ANSWER_WITHIN);
        let answer = self.call(&answering.ctx, message).await;
        answer.map_err(|err| match answering.ctx.err() {
            Some(ended) => ended.into(),
            None => err,
        })
    }

    /// The machines, with the live agents that somebody sees who sees such profiles.
    pub async fn machine_readings(
        &self,
        sees: impl Fn(&str) -> bool,
    ) -> Result<Vec<MachineReading>, PartError> {
        let own = self.store.self_machine().await?;
        let mut rows = self.store.list_outposts().await?;
        rows.sort_by_key(|row| to_lower(&row.name));
        let mut agents: HashMap<String, MachineAgents> = HashMap::new();
        for session in self.store.sessions("").await {
            if session.state == RECOVERABLE || !sees(&session.profile_id) {
                continue;
            }
            let on = self.machine_for(session.host.as_deref().unwrap_or_default());
            let count = agents.entry(on.id().into()).or_default();
            count.live += 1;
            count.working += i64::from(session.state == WORKING);
        }
        let home = self.enrollment_status().is_home();
        let here = std::iter::once((own, HERE));
        let reached = rows.into_iter().map(|row| {
            let dial = self.machines.outposts.dial(&row.id).map(|dial| dial.view());
            let (_, reach) = outposts::reach(home, dial.as_ref());
            (row, reach)
        });
        let read = here.chain(reached).map(|(row, reach)| MachineReading {
            reach: reach.into(),
            agents: agents.get(&row.id).cloned().unwrap_or_default(),
            clones: self.last_scan(&row.id),
            id: row.id,
            name: row.name,
            groups: row.groups,
            ..MachineReading::default()
        });
        Ok(read.collect())
    }
}

fn judge(reading: &mut MachineReading, ctx: &CancelCtx) {
    let Some(vitals) = &reading.vitals else {
        reading.health = HEALTH_UNREACHABLE.into();
        if reading.reason.is_none() {
            let reason = unanswered_reason(&reading.reach).map(str::to_string);
            let cause = || ctx.err().map(|ended| ended.to_string());
            reading.reason = Some(reason.or_else(cause).unwrap_or_default());
        }
        return;
    };
    let (health, reason) = machinehealth::of(vitals);
    reading.health = health;
    reading.reason = Some(reason).filter(|reason| !reason.is_empty());
}

pub fn answered_point(kind: &str, reading: &MachineReading) -> String {
    let machine = match &reading.reach[..] {
        HERE => HERE,
        _ => &reading.id,
    };
    format!("{MACHINE_ANSWERED}:{kind}:{machine}")
}
