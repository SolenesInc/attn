//! Agents whose work is done: each is asked first, then marked, and closed when the user settles it.

use std::sync::Arc;
use std::time::SystemTime;

use attn_foundation::{setting, who};
use attn_harness::attention::{LogEntry, LogKind, Seed, Verdict};
use attn_protocol::{SessionAttention, SupervisorNoticeKind};
use attn_rt::BoxFuture;
use attn_session_monitor::View;
use attn_store::SessionClose;
use attn_transcript::prompts;

use crate::attention::NOTICE_ANSWER_WINDOW;
use crate::attention::actions::notice_deadline;
use crate::attention::checkpoints::CLOSED;
use crate::attention::ledger::{rests, turn_owed};
use crate::prelude::*;
use attnd_base::monitor::attention::ledger::session_attention;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::monitor::attention::ledger::{EntryId, FinishedAgent};

const FINISHED_TIMER: &str = "attention_finished";

const NOTICE_KEY: &str = "finished";

const SETTLED_WHEN_FINISHED: &str = "it had finished and its turn was settled";

#[methods]
impl Daemon {
    pub(super) async fn check_finished(self: &Arc<Self>, entry: &LogEntry) {
        let session = &entry.session;
        let noticed = self
            .monitors
            .attention
            .kept
            .lock()
            .finished
            .contains_key(session);
        if noticed {
            self.mark_finished(entry).await;
            return;
        }
        let tools = self
            .session_carries_agent_tools(session.as_str())
            .await
            .to_string();
        let values = [("reason", &*entry.reason), ("agent_tools", &*tools)];
        let text = prompts::render_text("attention", "finished-check", &values);
        let to = who::Address::session(session.as_str());
        let sent = self.send_supervisor_notice(
            SupervisorNoticeKind::FinishedCheck,
            entry,
            to,
            NOTICE_KEY,
            text,
        );
        if !sent.await {
            return;
        }
        let view = self.runtime_view(session.as_str()).await;
        let (noticed_at, silent) = (self.clock.wall(), view.record.core.last_model_request_at);
        self.append_attention_log(&LogEntry {
            kind: Some(LogKind::Notice),
            at: Some(noticed_at),
            session: session.clone(),
            to: session.clone(),
            checkpoint: entry.checkpoint,
            verdict_at: entry.at,
            verdict: entry.verdict,
            decider: entry.decider.clone(),
            label: entry.label,
            reason: entry.reason.clone(),
            silent_since: silent,
            ..LogEntry::default()
        })
        .await;
        let mut kept = self.monitors.attention.kept.lock();
        let mut agent = FinishedAgent {
            id: kept.next_id(),
            verdict: entry.clone(),
            noticed_at: Some(noticed_at),
            silent,
            ..FinishedAgent::default()
        };
        self.arm_finished(
            session.as_str(),
            &mut agent,
            noticed_at + NOTICE_ANSWER_WINDOW,
        );
        kept.finished.insert(session.clone(), agent);
    }

    fn arm_finished(self: &Arc<Self>, session: &str, agent: &mut FinishedAgent, at: SystemTime) {
        let (d, id, noticed) = (self.clone(), agent.id, session.to_string());
        let life = &self.life;
        let unanswered = move || -> BoxFuture<()> {
            Box::pin(async move { d.finished_unanswered(&noticed, id).await })
        };
        agent.asked = true;
        agent.deadline = Some(life.after_func_at(&self.clock, FINISHED_TIMER, at, unanswered));
    }

    async fn finished_unanswered(self: &Arc<Self>, session: &str, id: EntryId) {
        if !self.role.active() {
            return;
        }
        let noticed = {
            let kept = self.monitors.attention.kept.lock();
            let agent = kept.finished.get(session);
            let current = agent.filter(|agent| agent.id == id && agent.mark.is_none());
            current.map(|agent| (agent.verdict.clone(), agent.silent))
        };
        let view = self.runtime_view(session).await;
        if let Some((verdict, silent)) = noticed
            && view.record.core.last_model_request_at == silent
        {
            self.mark_finished(&verdict).await;
        }
    }

    pub(super) async fn mark_finished(self: &Arc<Self>, entry: &LogEntry) {
        if !self.role.active() {
            return;
        }
        let session = &entry.session;
        if !self.on(&setting::ATTENTION_SUPERVISOR) {
            let reason = &entry.reason;
            self.logf(&format!(
                "attention: session={session} would mark it finished: {reason}"
            ));
            return;
        }
        if self
            .store
            .across_profiles("attention supervisor checks whether the finished session is open")
            .session(session.as_str())
            .await
            .is_none()
        {
            return;
        }
        let view = self.runtime_view(session.as_str()).await;
        if !rests(&view.record.core.state) {
            return;
        }
        let silent = view.record.core.last_model_request_at;
        {
            let mut kept = self.monitors.attention.kept.lock();
            let id = kept.next_id();
            let new = || FinishedAgent {
                id,
                verdict: entry.clone(),
                ..FinishedAgent::default()
            };
            let agent = kept.finished.entry(session.clone()).or_insert_with(new);
            agent.deadline = None;
            agent.silent = silent;
            agent.mark = Some(session_attention(entry, entry.at));
        }
        self.append_attention_log(&LogEntry {
            verdict_at: entry.at,
            verdict: entry.verdict,
            decider: entry.decider.clone(),
            label: entry.label,
            reason: entry.reason.clone(),
            silent_since: silent,
            ..self.ended(LogKind::Marked, session.as_str())
        })
        .await;
        self.broadcast_session_state_changed(session.as_str()).await;
    }

    pub(super) async fn unmark_after_model_request(self: &Arc<Self>, session: &str, view: &View) {
        let marked = {
            let mut kept = self.monitors.attention.kept.lock();
            let agent = kept.finished.get_mut(session);
            let moved =
                agent.filter(|agent| agent.silent != view.record.core.last_model_request_at);
            moved.is_some_and(|agent| {
                agent.deadline = None;
                agent.mark.take().is_some()
            })
        };
        if marked {
            self.append_attention_log(&self.ended(LogKind::Unmarked, session))
                .await;
            self.broadcast_session_state_changed(session).await;
        }
    }

    pub(super) async fn end_finished(self: &Arc<Self>, session: &str) {
        if self.forget_finished(session).await {
            self.broadcast_session_state_changed(session).await;
        }
    }

    /// Whether it was marked.
    pub(super) async fn forget_finished(&self, session: &str) -> bool {
        let agent = self.monitors.attention.kept.lock().finished.remove(session);
        let Some(agent) = agent else {
            return false;
        };
        let marked = agent.mark.is_some();
        drop(agent);
        self.append_attention_log(&self.ended(LogKind::FinishedEnded, session))
            .await;
        marked
    }

    pub(super) async fn resume_finished(self: &Arc<Self>, session: &str, view: &View) {
        self.unmark_after_model_request(session, view).await;
        let mut kept = self.monitors.attention.kept.lock();
        let (id, started_at) = (kept.next_id(), kept.started_at);
        let Some(agent) = kept.finished.get_mut(session) else {
            return;
        };
        if agent.mark.is_some()
            || agent.asked
            || agent.silent != view.record.core.last_model_request_at
        {
            return;
        }
        agent.id = id;
        let at = notice_deadline(agent.noticed_at, started_at);
        self.arm_finished(session, agent, at);
    }

    pub(super) fn finished_mark(&self, session: &str) -> Option<SessionAttention> {
        let kept = self.monitors.attention.kept.lock();
        let mark = kept.finished.get(session)?.mark.clone();
        drop(kept);
        mark.filter(|_| self.on(&setting::ATTENTION_SUPERVISOR))
    }

    /// Whether settling the session's turn closes it, and what went wrong when it does.
    pub(crate) async fn settle_closes_finished(
        self: &Arc<Self>,
        session: &str,
    ) -> (bool, Result<(), attn_harness::Error>) {
        if self.finished_mark(session).is_none() {
            return (false, Ok(()));
        }
        if turn_owed(&self.runtime_view(session).await) {
            return (false, Ok(()));
        }
        let closed = self
            .close_by_supervisor(session, SETTLED_WHEN_FINISHED)
            .await;
        if closed.is_ok() {
            self.notify_supervisor_close(session, SETTLED_WHEN_FINISHED)
                .await;
        }
        (true, closed)
    }

    /// False when the session's machine does not answer.
    pub(super) async fn close_finished_delegate(
        self: &Arc<Self>,
        entry: &LogEntry,
        stake: &Seed,
        verdict: &Verdict,
        worker: bool,
    ) -> bool {
        let session = &entry.session;
        let named = if stake.slug.is_empty() {
            &stake.id
        } else {
            &stake.slug
        };
        let reason = format!("its seed {named} was {}", stake.status);
        if !worker && !self.on(&setting::ATTENTION_SUPERVISOR) {
            self.record_verdict(entry, verdict).await;
            self.logf(&format!(
                "attention: session={session} would close it: {reason}"
            ));
            return true;
        }
        if let Err(err) = self.close_by_supervisor(session.as_str(), &reason).await {
            if self.outpost_unreachable(&err) {
                self.logf(&format!(
                    "attention: session={session} close deferred: {err}"
                ));
                return false;
            }
            self.record_verdict(entry, verdict).await;
            self.logf(&format!("attention: session={session} close: {err}"));
            return true;
        }
        match worker {
            true => self.kick_inbox(&who::Address::session(session.as_str())),
            false => {
                self.notify_supervisor_close(session.as_str(), &reason)
                    .await
            }
        }
        self.append_attention_log(entry).await;
        self.log_verdict(entry, verdict);
        self.record_follow_up(
            session.as_str(),
            entry.at,
            entry.checkpoint,
            verdict,
            CLOSED,
        )
        .await;
        true
    }

    async fn close_by_supervisor(
        self: &Arc<Self>,
        session: &str,
        reason: &str,
    ) -> Result<(), attn_harness::Error> {
        let close = SessionClose {
            by: Some(who::Actor::SUPERVISOR),
            reason: reason.into(),
            ..SessionClose::default()
        };
        let closing = self
            .begin_session_close_as_user(session, close, None)
            .await?;
        self.finish_session_close(closing).await;
        Ok(())
    }
}
