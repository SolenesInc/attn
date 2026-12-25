//! What a home takes in of an outpost's sessions once their bridge is up, and what the outpost tells it for that.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use attn_links::bridge::{self, Conn, Route};
use attn_rt::golang::rfc3339_nano;
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, gojson, pausepoint};
use attn_terminals::ptybackend::SessionInfo;
use serde::Serialize;

use crate::daemon::recovery::{Missing, PreviousRun};
use crate::daemon::route::Nothing;
use crate::daemon::{Daemon, End, Features};
use crate::pausepoints::{
    OUTPOST_MACHINE_READ, OUTPOST_RECOVERY_APPLIED, OUTPOST_RECOVERY_REPORTED,
    OUTPOST_RECOVERY_STARTED,
};

const RECOVER: &str = "recover";
const NO_TIME: &str = "0001-01-01T00:00:00Z";

gojson::from_json! {
    /// The terminals of the home's sessions that run on this machine, and whether each other one still does.
    #[derive(Serialize)]
    #[serde(rename_all = "PascalCase")]
    pub struct Report {
        live: BTreeMap<String, Live>,
        probes: BTreeMap<String, Probe>,
    }

    #[derive(Serialize)]
    #[serde(rename_all = "PascalCase")]
    struct Live {
        info: Info,
        have_info: bool,
    }

    #[derive(Serialize)]
    #[serde(rename_all = "PascalCase")]
    struct Probe {
        alive: bool,
        error: String,
    }

    #[derive(Serialize)]
    #[serde(rename_all = "PascalCase")]
    struct Info {
        #[serde(rename = "SessionID")]
        session_id: String,
        agent: String,
        #[serde(rename = "CWD")]
        cwd: String,
        running: bool,
        state: String,
        title: String,
        last_signal: Signal,
        has_last_signal: bool,
        cols: u16,
        rows: u16,
        #[serde(rename = "PID")]
        pid: i32,
        last_seq: u32,
        exit_code: Option<i32>,
        exit_signal: Option<String>,
    }

    #[derive(Serialize)]
    #[serde(rename_all = "PascalCase")]
    struct Signal {
        source: String,
        claim: String,
        detail: String,
        at: String,
    }
}
gojson::to_json!(Report, Live, Probe, Info, Signal);

impl Report {
    /// The terminals that run there, and those that may.
    fn running(&self) -> Vec<String> {
        let maybe = self.probes.iter().filter(|(_, probe)| probe.maybe());
        let running: BTreeSet<&String> = (self.live.keys())
            .chain(maybe.map(|(terminal, _)| terminal))
            .collect();
        running.into_iter().cloned().collect()
    }
}

impl Probe {
    /// Whether the terminal runs, or nobody could tell.
    fn maybe(&self) -> bool {
        self.alive || !self.error.is_empty()
    }
}

/// Whether one of the terminals runs, or why nobody could tell of one.
fn running_among<'a>(probes: impl Iterator<Item = &'a Probe>) -> Result<bool, String> {
    let mut alive = false;
    let mut unknown = None;
    for probe in probes {
        alive |= probe.alive;
        if !probe.error.is_empty() {
            unknown = Some(probe.error.clone());
        }
    }
    unknown.map_or(Ok(alive), Err)
}

impl From<SessionInfo> for Info {
    fn from(info: SessionInfo) -> Info {
        let has_last_signal = info.last_signal.is_some();
        let last_signal = match info.last_signal {
            Some(seen) => Signal {
                source: seen.source,
                claim: seen.claim,
                detail: seen.detail,
                at: rfc3339_nano(seen.at),
            },
            None => Signal {
                at: NO_TIME.into(),
                ..Signal::default()
            },
        };
        Info {
            session_id: info.session_id,
            agent: info.agent,
            cwd: info.cwd,
            running: info.running,
            state: info.state,
            title: info.title,
            last_signal,
            has_last_signal,
            cols: info.cols,
            rows: info.rows,
            pid: info.pid,
            last_seq: info.last_seq,
            exit_code: info.exit_code,
            exit_signal: info.exit_signal,
        }
    }
}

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
                    Ok(serving.outpost_machine_report().await)
                };
                bridge::answer(&ctx, incoming, report).await
            },
        );
    });
}

impl Daemon {
    async fn outpost_machine_report(&self) -> Report {
        let ctx = self.life.ctx();
        let mut report = Report::default();
        for session in self.store.sessions("").await {
            if self.copied_session(&session.id).await {
                for terminal in self.terminals.of(&session.id) {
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
        pausepoint::at(OUTPOST_MACHINE_READ).await;
        self.monitors.index.views_changed.send_replace(());
        report
    }

    /// The terminals of the session that run on this machine, or may run here, without those just removed.
    pub async fn running_session_terminals(
        &self,
        session: &str,
        removed: &[String],
    ) -> Vec<String> {
        let mut running = Vec::new();
        for terminal in self.terminals.of(session) {
            if removed.contains(&terminal) {
                continue;
            }
            let probe = self.recovered_terminal(&terminal).await;
            if probe.maybe() {
                running.push(terminal);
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
        for session in self.store.sessions("").await {
            if session.host.as_deref() != Some(host) {
                continue;
            }
            placed.push((session.id.clone(), self.terminals.of(&session.id)));
            if !self.hidden(&session.id).await {
                previous.sessions.insert(session.id);
            }
        }
        let route = Route::new();
        let report = conn.call(ctx, RECOVER, &Nothing {}, &route).await?;
        let report: Report = serde_json::from_str(report.text())?;
        pausepoint::at(OUTPOST_RECOVERY_REPORTED).await;
        self.recover_records(host, &report, &previous, &placed)
            .await;
        let running = report.running();
        for (session, _) in &placed {
            self.reconcile_remote_terminals(ctx, session, &running)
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
        placed: &[(String, Vec<String>)],
    ) {
        let live = |terminals: &[String]| {
            let mut terminals = terminals.iter();
            terminals.any(|terminal| report.live.contains_key(terminal))
        };
        let shown: BTreeSet<&str> = placed
            .iter()
            .filter(|(_, terminals)| live(terminals))
            .map(|(session, _)| &**session)
            .collect();
        let terminals: Vec<String> = report.live.keys().cloned().collect();
        for session in self.interrupted_closes_on(host).await {
            let shown = shown.contains(&*session);
            self.finish_interrupted_close(&session, shown, true, &terminals)
                .await;
        }
        for (session, terminals) in placed {
            if !previous.sessions.contains(session) || shown.contains(&**session) {
                continue;
            }
            let probes = terminals.iter();
            let probes = probes.filter_map(|terminal| report.probes.get(terminal));
            let missing = Missing {
                running: running_among(probes),
                settle: true,
                asked: Some((host, terminals)),
            };
            self.recover_missing_session(previous, session, missing)
                .await;
        }
    }

    /// Looks at the inboxes of the outpost's sessions, whose messages may have waited for its bridge.
    pub async fn kick_outpost_inboxes(self: &Arc<Self>, host: &str) {
        if !self.role.active() {
            return;
        }
        for session in self.store.sessions("").await {
            if session.host.as_deref() == Some(host) {
                self.kick_session_inbox_addresses(session.id);
            }
        }
        self.kick_waiting_tenders_on(host).await;
    }
}
