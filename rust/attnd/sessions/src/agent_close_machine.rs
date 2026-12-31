//! What the machine of an agent does while the home closes its session.

use std::sync::Arc;

use attn_harness::harness::{Ending, Kind, RunEnd, RunEndReason};
use attn_protocol::{AgentLaunchCloseMessage, AgentLaunchCloseResult, SessionID};
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, pausepoint};
use attn_session_monitor::RunRecord;
use attn_store::AgentDriverReportCursor;
use futures_util::future::BoxFuture;

use crate::prelude::*;
use crate::session_lifetime::is_chat;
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

pub fn encode_run(run: RunRecord) -> Result<String, serde_json::Error> {
    serde_json::to_string(&run)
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
    serde_json::from_str(driver)
}

#[methods]
impl Daemon {
    async fn close_agent_machine(
        self: Arc<Self>,
        _: CancelCtx,
        m: AgentLaunchCloseMessage,
    ) -> Result<AgentLaunchCloseResult, PartError> {
        let id = m.session_id.as_str();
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
                self.forget_last_read(id).await;
                if let Some(monitor) = &monitor {
                    monitor.clear_forced_stop();
                    monitor.reopen_usage();
                    monitor.reset_input().await;
                    let conversation = self
                        .store
                        .across_profiles("restore transcript watcher on cancelled agent close")
                        .session_conversation(id)
                        .await;
                    let path = attn_git::checkout::LocalPath::saved_here(
                        &conversation.transcript_path,
                        "monitor runs on the session's machine",
                    );
                    monitor.ensure_transcript_watcher(path.as_str());
                }
                let driver = decode_run(m.driver.as_deref())?;
                if let Some(monitor) = monitor.filter(|_| !driver.id.is_empty()) {
                    monitor.restore_run(driver).await;
                }
            }
            DRAIN => {
                self.read_or_owe_last_messages(&m.session_id).await;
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
                let kind = m.kind.as_ref().and_then(Kind::from_wire);
                let agent = m.agent.unwrap_or_default();
                let adapter = self
                    .harnesses()
                    .adapter_of(&agent, kind.unwrap_or(Kind::Terminal));
                let profile = m.profile.unwrap_or_default().into_inner();
                let deletes_log = !m.keeps_log.unwrap_or_default();
                if kind == Some(Kind::Chat) {
                    self.owe_last_read(&m.session_id, &agent, &profile, deletes_log)
                        .await;
                }
                let ending = Ending {
                    session: m.session_id,
                    profile,
                    released: m.conversation.unwrap_or_default(),
                    keeps_log: !deletes_log,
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

    /// A chat's log is read once its agent has ended. Any other transcript is read before the session closes, because
    /// nobody finds it here afterwards.
    async fn read_or_owe_last_messages(self: &Arc<Self>, id: &SessionID) {
        let store = self.store.across_profiles("reads a session that closes");
        match store.session(id.as_str()).await {
            Some(chat) if is_chat(&chat) => {
                self.owe_last_read(id, &chat.agent, chat.profile_id.as_str(), false)
                    .await;
            }
            _ => self.read_messages_now(id.as_str()).await,
        }
    }

    pub async fn agent_close_call(
        self: &Arc<Self>,
        asked: AgentLaunchCloseMessage,
    ) -> Result<AgentLaunchCloseResult, PartError> {
        let session = asked.session_id.clone();
        let answered = self.call(&CancelCtx::background(), asked).await;
        match answered {
            Err(err)
                if !self.session_host(session.as_str()).await.is_empty()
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
        session_id: attn_protocol::SessionID::new(session),
        phase: phase.into(),
        ..AgentLaunchCloseMessage::default()
    }
}
