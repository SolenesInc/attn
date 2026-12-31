//! What a home takes in of an outpost's sessions once their bridge is up, and what the outpost tells it for that.

use std::collections::BTreeSet;
use std::sync::Arc;

use attn_links::bridge;
use attn_links::bridge::{Conn, Route};
use attn_links::messages::{Info, Live, Probe, Report, running_among};
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, pausepoint};

use crate::prelude::*;
use attnd_base::daemon::recovery::Missing;
use attnd_base::daemon::route::Nothing;
use attnd_base::pausepoints::{
    OUTPOST_MACHINE_READ, OUTPOST_RECOVERY_APPLIED, OUTPOST_RECOVERY_REPORTED,
    OUTPOST_RECOVERY_STARTED,
};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{End, Features};
use attnd_state::daemon::recovery::PreviousRun;

const RECOVER: &str = "recover";

pub fn register(f: &mut Features) {
    f.bridge_channel(End::Outpost, RECOVER, |d, conn, incoming| async move {
        let serving = d.clone();
        d.serve_outpost_channel(
            &conn,
            incoming,
            "reportOutpostMachine",
            |ctx, incoming| async move {
                let report = |_, _| async move {
                    serving.recovered().await?;
                    Ok::<_, String>(serving.outpost_machine_report().await)
                };
                bridge::answer(&ctx, incoming, report).await
            },
        );
    });
}

#[methods]
impl Daemon {
    async fn outpost_machine_report(&self) -> Report {
        let ctx = self.life.ctx();
        let mut report = Report::default();
        for session in self
            .store
            .across_profiles("outpost recovery report inspects copied sessions across profiles")
            .sessions("")
            .await
        {
            if self.copied_session(session.id.as_str()).await {
                for terminal in self.terminals.of(session.id.as_str()) {
                    let probe = self.recovered_terminal(&terminal).await;
                    report.probes.insert(terminal, probe);
                }
            }
        }
        for terminal in self.backend.terminal_ids() {
            let Some(session) = self.terminals.showing(&terminal) else {
                continue;
            };
            if !self.copied_session(&session).await {
                continue;
            }
            let info = match self.adapter_terminal(&terminal).await {
                true => None,
                false => self.backend.session_info(ctx, &terminal).await.ok(),
            };
            let live = Live {
                have_info: info.is_some(),
                info: info.map(Info::from).unwrap_or_default(),
            };
            report.live.insert(terminal, live);
        }
        report.programs = self.programs_held_for_home();
        pausepoint::at(OUTPOST_MACHINE_READ).await;
        self.monitors.index.views_changed.send_replace(());
        report
    }

    /// The terminals of the session that run on this machine, or may run here, without those just removed.
    pub async fn running_session_terminals(
        &self,
        session: &str,
        removed: &[String],
    ) -> Vec<attn_protocol::TerminalID> {
        let mut running = Vec::new();
        for terminal in self.terminals.of(session) {
            if removed.contains(&terminal) {
                continue;
            }
            let probe = self.recovered_terminal(&terminal).await;
            if probe.maybe() {
                running.push(attn_protocol::TerminalID::new(terminal));
            }
        }
        running
    }

    async fn recovered_terminal(&self, terminal: &str) -> Probe {
        let ctx = self.life.ctx();
        if let Ok(info) = self.backend.session_info(ctx, terminal).await {
            return Probe {
                alive: info.running,
                ..Probe::default()
            };
        }
        match self.backend.session_likely_alive(ctx, terminal).await {
            Ok(alive) => Probe {
                alive,
                ..Probe::default()
            },
            Err(err) => Probe {
                error: err.to_string(),
                ..Probe::default()
            },
        }
    }

    /// Brings the sessions of the outpost in line with what runs there.
    pub async fn recover_outpost(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        host: &str,
        conn: &Conn,
    ) -> Result<(), PartError> {
        pausepoint::at(OUTPOST_RECOVERY_STARTED).await;
        let mut previous = PreviousRun {
            sessions: BTreeSet::new(),
            recovery_began: self.clock.wall(),
        };
        let mut placed = Vec::new();
        for session in self
            .store
            .across_profiles(
                "outpost recovery reconciles sessions hosted on outpost across profiles",
            )
            .sessions("")
            .await
        {
            if session.host.as_deref() != Some(host) {
                continue;
            }
            placed.push((session.id.clone(), self.terminals.of(session.id.as_str())));
            if !self.hidden(session.id.as_str()).await {
                previous.sessions.insert(session.id.into_inner());
            }
        }
        let route = Route::new();
        let report = conn.call(ctx, RECOVER, &Nothing {}, &route).await?;
        let report: Report = serde_json::from_str(report.text())?;
        pausepoint::at(OUTPOST_RECOVERY_REPORTED).await;
        self.stop_unwanted_programs(host, &report.programs);
        self.recover_records(host, &report, &previous, &placed)
            .await;
        let running: Vec<attn_protocol::TerminalID> = report
            .running()
            .into_iter()
            .map(attn_protocol::TerminalID::new)
            .collect();
        for (session, _) in &placed {
            self.reconcile_remote_terminals(ctx, session.as_str(), &running)
                .await?;
        }
        pausepoint::at(OUTPOST_RECOVERY_APPLIED).await;
        Ok(())
    }

    /// Goes on with the closes of the outpost's sessions, and settles those whose agents no longer run there.
    async fn recover_records(
        self: &Arc<Self>,
        host: &str,
        report: &Report,
        previous: &PreviousRun,
        placed: &[(attn_protocol::SessionID, Vec<String>)],
    ) {
        let live = |terminals: &[String]| {
            let mut terminals = terminals.iter();
            terminals.any(|terminal| report.live.contains_key(terminal))
        };
        let shown: BTreeSet<&str> = placed
            .iter()
            .filter(|(_, terminals)| live(terminals))
            .map(|(session, _)| session.as_str())
            .collect();
        let terminals: Vec<String> = report.live.keys().cloned().collect();
        for session in self.interrupted_closes_on(host).await {
            let shown = shown.contains(&*session);
            self.finish_interrupted_close(&session, shown, true, &terminals)
                .await;
        }
        for (session, terminals) in placed {
            if !previous.sessions.contains(session.as_str()) || shown.contains(session.as_str()) {
                continue;
            }
            let probes = terminals.iter();
            let probes = probes.filter_map(|terminal| report.probes.get(terminal));
            let missing = Missing {
                running: running_among(probes),
                settle: true,
                asked: Some((host, terminals)),
            };
            self.recover_missing_session(previous, session.as_str(), missing)
                .await;
        }
    }

    /// Looks at the inboxes of the outpost's sessions, whose messages may have waited for its bridge.
    pub async fn kick_outpost_inboxes(self: &Arc<Self>, host: &str) {
        if !self.role.active() {
            return;
        }
        for session in self
            .store
            .across_profiles("outpost reconnect kicks session inboxes across profiles")
            .sessions("")
            .await
        {
            if session.host.as_deref() == Some(host) {
                self.kick_session_inbox_addresses(session.id);
            }
        }
        self.kick_waiting_tenders_on(host).await;
    }
}
