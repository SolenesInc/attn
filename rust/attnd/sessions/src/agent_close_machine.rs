//! What the machine of an agent does while the home closes its session.

use std::sync::Arc;

use attn_harness::harness::{Ending, Kind, RunEnd, RunEndReason};
use attn_protocol::{AgentLaunchCloseMessage, AgentLaunchCloseResult};
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, pausepoint};
use attn_session_monitor::RunRecord;
use attn_store::AgentDriverReportCursor;
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};

use crate::prelude::*;
use attnd_base::machines::awaited::outpost_lost;
use attnd_base::pausepoints;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub const PREPARE: &str = "prepare";

pub const CANCEL: &str = "cancel";

pub const DRAIN: &str = "drain";

pub const COMMITTED: &str = "committed";

pub const RELEASED: &str = "released";

pub const NOTIFY: &str = "notify";

pub fn register(f: &mut Features) {
    f.commands.machine(false, Daemon::close_agent_machine);
}

/// A run, as the home and the machine give it to each other.
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct DriverRun {
    route: String,
    owner: String,
    #[serde(rename = "ID")]
    id: String,
    sequence: u64,
    note: String,
    path: String,
}

pub fn encode_run(run: RunRecord) -> Result<String, serde_json::Error> {
    serde_json::to_string(&DriverRun {
        route: run.route,
        owner: run.owner,
        id: run.id,
        sequence: run.sequence,
        note: run.note,
        path: run.path,
    })
}

pub fn encode_cursor(run: &AgentDriverReportCursor) -> Result<String, serde_json::Error> {
    encode_run(RunRecord {
        route: run.route.clone(),
        owner: run.plugin_name.clone(),
        id: run.run_id.clone(),
        sequence: run.seq,
        ..RunRecord::default()
    })
}

pub fn decode_run(driver: Option<&str>) -> Result<RunRecord, serde_json::Error> {
    let Some(driver) = driver else {
        return Ok(RunRecord::default());
    };
    let run: DriverRun = serde_json::from_str(driver)?;
    Ok(RunRecord {
        route: run.route,
        owner: run.owner,
        id: run.id,
        sequence: run.sequence,
        note: run.note,
        path: run.path,
    })
}

#[methods]
impl Daemon {
    async fn close_agent_machine(
        self: Arc<Self>,
        _: CancelCtx,
        m: AgentLaunchCloseMessage,
    ) -> Result<AgentLaunchCloseResult, PartError> {
        let id = &*m.session_id;
        let monitor = self.session_monitor(id);
        let mut result = AgentLaunchCloseResult::default();
        match &*m.phase {
            PREPARE => {
                let mut ended = RunRecord::default();
                if let Some(monitor) = monitor {
                    monitor.mark_forced_stop();
                    ended = monitor.end_run().await;
                }
                result.driver = Some(encode_run(ended)?);
            }
            CANCEL => {
                if let Some(monitor) = &monitor {
                    monitor.clear_forced_stop();
                    monitor.reopen_usage();
                    monitor.reset_input().await;
                    let conversation = self
                        .store
                        .across_profiles("restore transcript watcher on cancelled agent close")
                        .session_conversation(id)
                        .await;
                    monitor.ensure_transcript_watcher(&conversation.transcript_path);
                }
                let driver = decode_run(m.driver.as_deref())?;
                if let Some(monitor) = monitor.filter(|_| !driver.id.is_empty()) {
                    monitor.restore_run(driver).await;
                }
            }
            DRAIN => {
                let Some(monitor) = monitor else {
                    return Ok(result);
                };
                monitor.fence_input().await;
                monitor.close_usage().await;
                monitor.end_runs_at_close().await;
                if !monitor.refresh().await {
                    return Err(format!("final monitor view for {id} was not saved").into());
                }
                let view = self.session_runtime_view(id).await.unwrap_or_default();
                result.view = Some(serde_json::to_string(&view)?);
                pausepoint::at(pausepoints::AGENT_CLOSE_DRAINED).await;
            }
            COMMITTED => {
                if let Some(copy) = m.copy.filter(|copy| !copy.is_empty())
                    && let Some(home) = self.home_bridge()
                {
                    let home_id = &home.peer().home_id;
                    let applied = self.apply_outpost_copy(home.ctx(), home_id, copy, "");
                    if let Err(err) = applied.await {
                        self.logf(&format!("apply closed session copy for {id}: {err}"));
                    }
                }
                self.forget_monitor(id).await;
            }
            RELEASED => {
                let kind = m.kind.as_deref().and_then(Kind::read);
                let agent = m.agent.unwrap_or_default();
                let adapter = self
                    .harnesses()
                    .adapter_of(&agent, kind.unwrap_or(Kind::Terminal));
                let ending = Ending {
                    session: m.session_id,
                    profile: m.profile.unwrap_or_default(),
                    released: m.conversation.unwrap_or_default(),
                    keeps_log: m.keeps_log.unwrap_or_default(),
                };
                adapter.end(self.life.ctx(), ending).await;
            }
            NOTIFY => {
                let driver = decode_run(m.driver.as_deref())?;
                if driver.id.is_empty() {
                    return Ok(result);
                }
                let agent = m.agent.unwrap_or_default();
                let adapter = self.harnesses().adapter_of(&agent, Kind::Terminal);
                let end = RunEnd {
                    session: m.session_id,
                    terminal: m.terminal_id.unwrap_or_default(),
                    owner: driver.owner,
                    run: driver.id,
                    reason: RunEndReason::Killed,
                    exit_code: None,
                    signal: m.signal.unwrap_or_default(),
                };
                self.run_ended(&*adapter, end).await;
            }
            phase => {
                let phase = attn_rt::golang::quote(phase);
                return Err(format!("unknown agent close phase {phase}").into());
            }
        }
        Ok(result)
    }

    pub async fn agent_close_call(
        self: &Arc<Self>,
        asked: AgentLaunchCloseMessage,
    ) -> Result<AgentLaunchCloseResult, PartError> {
        let session = asked.session_id.clone();
        let answered = self.call(&CancelCtx::background(), asked).await;
        match answered {
            Err(err)
                if !self.session_host(&session).await.is_empty()
                    && !self.bridge_answered(&err)
                    && !self.outpost_unreachable(&err) =>
            {
                Err(outpost_lost(err.to_string()))
            }
            answered => answered,
        }
    }

    /// Ends the runs of the session on its machine, and takes what its monitor held last.
    pub fn drain_agent_before_close<'a>(
        self: &'a Arc<Self>,
        id: &'a str,
    ) -> BoxFuture<'a, Result<(), PartError>> {
        Box::pin(self.drain_agent(id))
    }

    async fn drain_agent(self: &Arc<Self>, id: &str) -> Result<(), PartError> {
        let drained = self.agent_close_call(phase_of(id, DRAIN)).await?;
        let Some(view) = drained.view else {
            return Ok(());
        };
        if self.session_host(id).await.is_empty() {
            return Ok(());
        }
        let view = serde_json::from_str(&view)?;
        match self.apply_home_view(id, view, None).await {
            true => Ok(()),
            false => Err(format!("final monitor view for {id} was not applied").into()),
        }
    }
}

/// Asks the session's machine for one phase of the close.
pub fn phase_of(session: &str, phase: &str) -> AgentLaunchCloseMessage {
    AgentLaunchCloseMessage {
        session_id: session.into(),
        phase: phase.into(),
        ..AgentLaunchCloseMessage::default()
    }
}
