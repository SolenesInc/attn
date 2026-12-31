//! What follows from a verdict: a question to the agent or its dispatcher first, and the user's turn when neither answers.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_foundation::who::Address;
use attn_foundation::{sessionref, setting, statemarker};
use attn_garden::inbox;
use attn_garden::inbox::Item;
use attn_harness::attention;
use attn_harness::attention::{
    Background, Checkpoint, Facts, Kind, Label, LogEntry, LogKind, Recipient, Task, Verdict,
};
use attn_protocol::{Session, SessionAttention, SessionID, SupervisorNotice, SupervisorNoticeKind};
use attn_rt::golang::quote;
use attn_rt::{BoxFuture, golang};
use attn_session_monitor::View;
use attn_transcript::prompts;

use crate::attention::checkpoints::ELAPSED_STEPS;
use crate::attention::ledger::{
    WaitMoved, noticed_verdict, rests, silent_since, turn_owed, waits_on_background,
};
use crate::attention::{NOTICE_ANSWER_WINDOW, NOTICE_HOLD_AT_START};
use crate::prelude::*;
use attnd_base::monitor::attention::ledger::stamp;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::monitor::attention::ledger::{DispatcherNotice, EntryId, Kept, Wait};

const NOTICE_TIMER: &str = "attention_notice";

const NOTICE_SOURCE: &str = "attention-supervisor";

const WAIT_NOTICE_KEY: &str = "background-wait";

/// What is written down once a verdict was acted on, and not before: a machine out of reach leaves it for later.
#[derive(Clone, Copy)]
pub(super) enum Noted<'a> {
    Verdict(&'a Verdict),
    Escalation,
}

pub enum Raised {
    /// The session's machine does not answer, so the verdict waits.
    Deferred,
    Done,
    AskedDispatcher(SessionID),
}

fn only_the_user_can_act(entry: &LogEntry) -> bool {
    entry.verdict == Some(Kind::Open)
        && matches!(entry.label, Some(Label::AsksYou | Label::UnreadReport))
}

fn asks_user(entry: &LogEntry) -> bool {
    entry.verdict == Some(Kind::Open) && entry.label == Some(Label::AsksYou)
}

#[methods]
impl Daemon {
    async fn note(self: &Arc<Self>, entry: &LogEntry, noted: Noted<'_>) {
        match noted {
            Noted::Verdict(verdict) => {
                if entry.verdict != Some(Kind::Finished) && entry.decider != attention::DECIDER_NONE
                {
                    self.end_finished(entry.session.as_str()).await;
                }
                self.record_verdict(entry, verdict).await;
            }
            Noted::Escalation => self.record_escalation(entry).await,
        }
    }

    /// Whether the verdict was acted on, and the dispatcher that was asked.
    pub(super) async fn act_on_verdict(
        self: &Arc<Self>,
        entry: &LogEntry,
        facts: &Facts,
        verdict: &Verdict,
    ) -> (bool, Option<SessionID>) {
        let noted = Noted::Verdict(verdict);
        let finished = entry.verdict == Some(Kind::Finished);
        if facts.turn_owed || facts.open_tool.is_some() || finished && !rests(&facts.state) {
            self.note(entry, noted).await;
            return (true, None);
        }
        if let Some(stake) = &facts.stake
            && attention::closes_agent(&entry.decider)
        {
            return (
                self.close_finished_delegate(entry, stake, verdict, facts.done_worker.is_some())
                    .await,
                None,
            );
        }
        let view = self.runtime_view(entry.session.as_str()).await;
        let elapsed = entry.checkpoint.is_some_and(Checkpoint::elapsed);
        if elapsed && waits_on_background(&view) && !only_the_user_can_act(entry) {
            self.note(entry, noted).await;
            let early = entry.checkpoint == Some(Checkpoint::Elapsed20m);
            if !early || entry.verdict == Some(Kind::Open) {
                self.check_on_wait(entry, facts, &view).await;
            }
            return (true, None);
        }
        match self.raise(entry, noted).await {
            Raised::Deferred => (false, None),
            Raised::Done => (true, None),
            Raised::AskedDispatcher(dispatcher) => (true, Some(dispatcher)),
        }
    }

    async fn raise(self: &Arc<Self>, entry: &LogEntry, noted: Noted<'_>) -> Raised {
        if !matches!(entry.verdict, Some(Kind::Open | Kind::Finished)) {
            self.note(entry, noted).await;
            return Raised::Done;
        }
        let speaks_to_user =
            asks_user(entry) && self.bot_of_worker(entry.session.as_str()).await.is_none();
        if !speaks_to_user
            && let Some(dispatcher) = self.dispatcher_to_ask(entry.session.as_str()).await
        {
            self.note(entry, noted).await;
            self.ask_dispatcher(dispatcher.as_str(), entry).await;
            return Raised::AskedDispatcher(dispatcher);
        }
        if entry.verdict == Some(Kind::Finished) {
            self.note(entry, noted).await;
            self.check_finished(entry).await;
            return Raised::Done;
        }
        match self.surface_attention(entry, noted).await {
            true => Raised::Done,
            false => Raised::Deferred,
        }
    }

    async fn dispatcher_to_ask(self: &Arc<Self>, session: &str) -> Option<SessionID> {
        let dispatch = self.garden_dispatch(session).await?;
        let stake = self.dispatch_crown(session).await.unwrap_or_default();
        let recipient = self.result_recipient(session, &stake, &dispatch).await;
        if recipient != Recipient::Dispatcher {
            return None;
        }
        self.overseer_of(session, &stake, &dispatch).await
    }

    /// Opens the user's turn. False when the session's machine does not answer.
    async fn surface_attention(self: &Arc<Self>, entry: &LogEntry, noted: Noted<'_>) -> bool {
        if !self.on(&setting::ATTENTION_SUPERVISOR) {
            self.note(entry, noted).await;
            return true;
        }
        let session = &entry.session;
        let surfaced = self
            .monitor_command(session.as_str(), "surface", None, "")
            .await;
        let opened_at = match surfaced {
            Ok(result) => result.opened_at.unwrap_or_default(),
            Err(err) => {
                let host = self.session_host(session.as_str()).await;
                if self.host_unavailable(&host, &err) {
                    self.logf(&format!(
                        "attention: session={session} surface deferred: {err}"
                    ));
                    return false;
                }
                self.note(entry, noted).await;
                self.logf(&format!(
                    "attention: session={session} surface refused: {err}"
                ));
                return true;
            }
        };
        self.note(entry, noted).await;
        let opened = match crate::parse_time(&opened_at) {
            Ok(opened) => opened,
            Err(err) => {
                self.logf(&format!("attention: session={session} surface: {err}"));
                return true;
            }
        };
        let surfaced = LogEntry {
            kind: Some(LogKind::Surfaced),
            at: opened,
            session: session.clone(),
            verdict_at: entry.at,
            verdict: entry.verdict,
            decider: entry.decider.clone(),
            label: entry.label,
            reason: entry.reason.clone(),
            ..LogEntry::default()
        };
        self.append_attention_log(&surfaced).await;
        self.monitors.attention.kept.lock().surface(&surfaced);
        self.broadcast_session_state_changed(session.as_str()).await;
        true
    }

    pub(super) async fn send_supervisor_notice(
        self: &Arc<Self>,
        kind: SupervisorNoticeKind,
        entry: &LogEntry,
        to: Address,
        key: &str,
        text: String,
    ) -> bool {
        let about = &entry.session;
        if !self.on(&setting::ATTENTION_SUPERVISOR) {
            let text = quote(&text);
            self.logf(&format!(
                "attention: session={about} would send {to} this notice: {text}"
            ));
            return false;
        }
        let checkpoint = entry.checkpoint.map(|checkpoint| checkpoint.to_string());
        let notice = SupervisorNotice {
            about: about.clone(),
            checkpoint: checkpoint.unwrap_or_default(),
            kind,
            verdict_at: stamp(entry.at),
        };
        let item = Item {
            id: String::new(),
            to: to.clone(),
            kind: inbox::NOTICE.into(),
            text,
            hint: String::new(),
            source: NOTICE_SOURCE.into(),
            key: key.into(),
            notice: Some(notice),
        };
        if let Err(err) = self.send_to_inbox(item).await {
            self.logf(&format!("attention: session={about} notice to {to}: {err}"));
            return false;
        }
        true
    }

    async fn check_on_wait(self: &Arc<Self>, entry: &LogEntry, facts: &Facts, view: &View) {
        let session = &entry.session;
        let noticed_at = self.clock.wall();
        let (id, since, previous) = {
            let mut kept = self.monitors.attention.kept.lock();
            let previous = kept.waits.remove(session);
            let id = kept.next_id();
            let since = previous
                .as_ref()
                .map_or(silent_since(view), |wait| wait.since);
            let mut wait = Wait {
                id,
                since,
                notice: entry.checkpoint,
                noticed_at: Some(noticed_at),
                silent: view.record.core.last_model_request_at,
                ..Wait::default()
            };
            self.arm_wait_deadline(
                session.as_str(),
                &mut wait,
                noticed_at + NOTICE_ANSWER_WINDOW,
            );
            kept.waits.insert(session.clone(), wait);
            (id, since, previous)
        };
        let answered = previous.as_ref().is_some_and(|wait| wait.answered);
        let answer = match answered {
            true => statemarker::strip(&facts.last_message).trim().to_string(),
            false => String::new(),
        };
        let text = wait_check_text(entry.checkpoint, facts, elapsed(since, noticed_at), &answer);
        let to = Address::session(session.as_str());
        let sent = self.send_supervisor_notice(
            SupervisorNoticeKind::WaitCheck,
            entry,
            to,
            WAIT_NOTICE_KEY,
            text,
        );
        if !sent.await {
            let mut kept = self.monitors.attention.kept.lock();
            if kept.end_wait(session.as_str(), id)
                && let Some(previous) = previous
            {
                kept.waits.insert(session.clone(), previous);
            }
            return;
        }
        drop(previous);
        self.append_attention_log(&LogEntry {
            kind: Some(LogKind::Notice),
            at: Some(noticed_at),
            session: session.clone(),
            to: session.clone(),
            checkpoint: entry.checkpoint,
            wait_since: since,
            silent_since: view.record.core.last_model_request_at,
            ..LogEntry::default()
        })
        .await;
    }

    fn arm_wait_deadline(self: &Arc<Self>, session: &str, wait: &mut Wait, at: SystemTime) {
        let (d, id, waiting) = (self.clone(), wait.id, SessionID::new(session));
        let (silent, notice) = (wait.silent, wait.notice);
        let life = &self.life;
        wait.deadline = Some(life.after_func_at(&self.clock, NOTICE_TIMER, at, move || {
            d.wait_unanswered(waiting, id, silent, notice)
        }));
    }

    fn wait_current(&self, session: &str, id: EntryId) -> bool {
        let kept = self.monitors.attention.kept.lock();
        kept.waits.get(session).is_some_and(|wait| wait.id == id)
    }

    fn wait_unanswered(
        self: Arc<Self>,
        session: SessionID,
        id: EntryId,
        silent: Option<SystemTime>,
        notice: Option<Checkpoint>,
    ) -> BoxFuture<()> {
        Box::pin(async move {
            if !self.role.active() || !self.wait_current(session.as_str(), id) {
                return;
            }
            let view = self.runtime_view(session.as_str()).await;
            if view.record.core.last_model_request_at != silent {
                return;
            }
            let reason = format!(
                "no model request within {} of the supervisor's {} check of its background wait",
                minutes_text(NOTICE_ANSWER_WINDOW),
                notice.map(checkpoint_age).unwrap_or_default()
            );
            let decider = "rule:notice_unanswered";
            if self
                .escalate_wait(session.as_str(), id, notice, decider, reason)
                .await
            {
                return;
            }
            let mut kept = self.monitors.attention.kept.lock();
            if let Some(wait) = kept.waits.get_mut(&session).filter(|wait| wait.id == id) {
                wait.deadline = None;
            }
        })
    }

    async fn escalate_kept_waiting(self: &Arc<Self>, session: &str, id: EntryId) {
        if !self.role.active() || !self.wait_current(session, id) {
            return;
        }
        let reason = "kept waiting after the supervisor's last check of its background wait";
        let last = Some(Checkpoint::Elapsed4h);
        self.escalate_wait(session, id, last, "rule:kept_waiting", reason.into())
            .await;
    }

    /// Ends the wait and opens the user's turn. False when the session's machine does not answer, and the wait goes on.
    async fn escalate_wait(
        self: &Arc<Self>,
        session: &str,
        id: EntryId,
        checkpoint: Option<Checkpoint>,
        decider: &str,
        reason: String,
    ) -> bool {
        let open = self
            .store
            .across_profiles("attention supervisor checks whether the waiting session is open")
            .session(session)
            .await
            .is_some();
        if open && self.on(&setting::ATTENTION_SUPERVISOR) {
            let entry = LogEntry {
                at: Some(self.clock.wall()),
                session: SessionID::new(session),
                checkpoint,
                verdict: Some(Kind::Open),
                decider: decider.into(),
                label: Some(Label::StuckWait),
                reason,
                ..LogEntry::default()
            };
            if let Raised::Deferred = self.raise(&entry, Noted::Escalation).await {
                return false;
            }
        }
        self.end_wait(session, id).await;
        true
    }

    pub(super) async fn resume_wait(self: &Arc<Self>, session: &str, view: &View) {
        let kept_waiting = {
            let mut kept = self.monitors.attention.kept.lock();
            let started_at = kept.started_at;
            let Some(wait) = kept.waits.get_mut(session) else {
                return;
            };
            if !wait.kept_waiting {
                if wait.answered || wait.deadline.is_some() {
                    return;
                }
                if view.record.core.last_model_request_at != wait.silent {
                    wait.answered = true;
                    return;
                }
                let at = notice_deadline(wait.noticed_at, started_at);
                self.arm_wait_deadline(session, wait, at);
                return;
            }
            wait.id
        };
        self.escalate_kept_waiting(session, kept_waiting).await;
    }

    pub(super) async fn observe_wait(
        self: &Arc<Self>,
        session: &str,
        previous: &View,
        view: &View,
    ) -> Option<BoxFuture<()>> {
        let attention = &self.monitors.attention;
        let moved = attention.kept.lock().observe_wait(session, previous, view);
        match moved {
            WaitMoved::No => None,
            WaitMoved::Over(id) => {
                self.end_wait(session, id).await;
                None
            }
            WaitMoved::KeptWaiting(id) => {
                let (d, session) = (self.clone(), session.to_string());
                Some(Box::pin(async move {
                    d.escalate_kept_waiting(&session, id).await;
                }))
            }
        }
    }

    async fn end_wait(&self, session: &str, id: EntryId) {
        if self.monitors.attention.kept.lock().end_wait(session, id) {
            self.append_attention_log(&self.ended(LogKind::WaitEnded, session))
                .await;
        }
    }

    pub(super) fn ended(&self, kind: LogKind, session: &str) -> LogEntry {
        LogEntry {
            kind: Some(kind),
            at: Some(self.clock.wall()),
            session: SessionID::new(session),
            ..LogEntry::default()
        }
    }

    async fn ask_dispatcher(self: &Arc<Self>, dispatcher: &str, entry: &LogEntry) {
        let delegate = &entry.session;
        let Some(record) = self
            .store
            .across_profiles("attention supervisor reads the delegate session to notify dispatcher")
            .session(delegate.as_str())
            .await
        else {
            return;
        };
        let finished = (entry.verdict == Some(Kind::Finished)).to_string();
        let user_next = self
            .bot_of_worker(delegate.as_str())
            .await
            .is_none()
            .to_string();
        let values = [
            ("delegate", &*self.session_display_name(&record)),
            ("session", &*sessionref::short(delegate.as_str())),
            ("finished", &*finished),
            ("user_next", &*user_next),
            ("reason", &*entry.reason),
        ];
        let text = prompts::render_text("attention", "delegate-check", &values);
        let Some(to) = self.work_mail_of(dispatcher).await else {
            return;
        };
        let key = format!("delegate/{delegate}");
        if !self
            .send_supervisor_notice(SupervisorNoticeKind::DelegateCheck, entry, to, &key, text)
            .await
        {
            return;
        }
        let asking = self.runtime_view(dispatcher).await;
        let view = self.runtime_view(delegate.as_str()).await;
        let notice = LogEntry {
            kind: Some(LogKind::Notice),
            at: Some(self.clock.wall()),
            session: delegate.clone(),
            to: SessionID::new(dispatcher),
            checkpoint: entry.checkpoint,
            stop: view.record.core.last_model_request_at,
            silent_since: asking.record.core.last_model_request_at,
            verdict_at: entry.at,
            verdict: entry.verdict,
            decider: entry.decider.clone(),
            label: entry.label,
            reason: entry.reason.clone(),
            ..LogEntry::default()
        };
        self.append_attention_log(&notice).await;
        self.await_dispatcher(notice);
    }

    fn await_dispatcher(self: &Arc<Self>, notice: LogEntry) {
        let mut kept = self.monitors.attention.kept.lock();
        if self.role.active() {
            self.arm_dispatcher_notice(&mut kept, notice);
        }
    }

    fn arm_dispatcher_notice(self: &Arc<Self>, kept: &mut Kept, notice: LogEntry) {
        let (id, started_at) = (kept.next_id(), kept.started_at);
        let deadline = notice_deadline(notice.at, started_at);
        let (d, asked) = (self.clone(), notice.clone());
        let life = &self.life;
        let timer = life.after_func_at(&self.clock, NOTICE_TIMER, deadline, move || {
            d.dispatcher_silent(asked, id)
        });
        let delegate = notice.session.clone();
        let timer = Some(timer);
        let pending = DispatcherNotice { id, notice, timer };
        kept.dispatcher_asks.insert(delegate, pending);
    }

    pub(super) fn resume_dispatcher_notice(self: &Arc<Self>, session: &str) {
        let mut kept = self.monitors.attention.kept.lock();
        if !self.role.active() {
            return;
        }
        let pending = kept.dispatcher_asks.get(session);
        let unarmed = pending.filter(|pending| pending.timer.is_none());
        if let Some(notice) = unarmed.map(|pending| pending.notice.clone()) {
            self.arm_dispatcher_notice(&mut kept, notice);
        }
    }

    fn dispatcher_silent(self: Arc<Self>, notice: LogEntry, id: EntryId) -> BoxFuture<()> {
        Box::pin(async move {
            if !self.role.active() {
                return;
            }
            let (delegate, dispatcher) = (&notice.session, &notice.to);
            {
                let mut kept = self.monitors.attention.kept.lock();
                let pending = kept.dispatcher_asks.get(delegate);
                if pending.is_none_or(|pending| pending.id != id) {
                    return;
                }
                kept.dispatcher_asks.remove(delegate);
            }
            let asked = self.session_runtime_view(dispatcher.as_str()).await;
            let answered = asked
                .is_some_and(|view| view.record.core.last_model_request_at != notice.silent_since);
            let view = self.runtime_view(delegate.as_str()).await;
            let moved =
                notice.stop.is_some() && view.record.core.last_model_request_at != notice.stop;
            let open = self
                .store
                .across_profiles("attention supervisor checks whether the delegate is still open")
                .session(delegate.as_str())
                .await
                .is_some();
            let ignored = !answered && !moved && open;
            let above = match ignored {
                true => self.chat_above_worker(delegate.as_str()).await,
                false => None,
            };
            let above = above.filter(|chat| chat != dispatcher);
            if ignored && above.is_none() {
                if notice.verdict == Some(Kind::Finished) {
                    self.mark_finished(&noticed_verdict(&notice)).await;
                } else if !self.surface_for_dispatcher(&notice, &view).await {
                    self.keep_dispatcher_notice(notice).await;
                    return;
                }
            }
            let entry = LogEntry {
                to: dispatcher.clone(),
                ..self.ended(LogKind::NoticeDeadline, delegate.as_str())
            };
            self.append_attention_log(&entry).await;
            if let Some(above) = above {
                self.ask_dispatcher(above.as_str(), &noticed_verdict(&notice))
                    .await;
            }
        })
    }

    async fn surface_for_dispatcher(self: &Arc<Self>, notice: &LogEntry, view: &View) -> bool {
        let elapsed = notice.checkpoint.is_some_and(Checkpoint::elapsed);
        if !self.on(&setting::ATTENTION_SUPERVISOR)
            || turn_owed(view)
            || self.snoozing(view.record.core.turn.snoozed_until)
            || !elapsed && !rests(&view.record.core.state)
            || self.bot_of_worker(notice.session.as_str()).await.is_some()
        {
            return true;
        }
        let window = minutes_text(NOTICE_ANSWER_WINDOW);
        let entry = LogEntry {
            at: Some(self.clock.wall()),
            session: notice.session.clone(),
            checkpoint: notice.checkpoint,
            verdict: Some(Kind::Open),
            decider: "rule:dispatcher_silent".into(),
            label: notice.label,
            reason: format!(
                "its dispatcher made no model request within {window} of the supervisor's notice: {}",
                notice.reason
            ),
            ..LogEntry::default()
        };
        self.surface_attention(&entry, Noted::Escalation).await
    }

    async fn keep_dispatcher_notice(&self, notice: LogEntry) {
        let delegate = notice.session.clone();
        let open = self
            .store
            .across_profiles("attention supervisor checks whether the delegate is still open")
            .session(delegate.as_str())
            .await
            .is_some();
        let mut kept = self.monitors.attention.kept.lock();
        if kept.loaded && open && !kept.dispatcher_asks.contains_key(&delegate) {
            let id = kept.next_id();
            let pending = DispatcherNotice {
                id,
                notice,
                timer: None,
            };
            kept.dispatcher_asks.insert(delegate, pending);
        }
    }

    pub(crate) fn decorate_session_attention(&self, session: &mut Session) {
        session.attention = None;
        let owed = session.turn_owed.unwrap_or_default();
        let Some(opened) = session.turn_opened_at.as_deref().filter(|_| owed) else {
            session.attention = self.finished_mark(session.id.as_str());
            return;
        };
        let opened = golang::parse_rfc3339(opened);
        let kept = self.monitors.attention.kept.lock();
        let surfaced = kept.surfaced.get(&session.id);
        let surfaced = surfaced.filter(|turn| opened.is_some() && turn.opened_at == opened);
        session.attention = surfaced.map(|turn| turn.attention.clone());
    }

    pub(crate) fn latest_attention_verdict(&self, session: &str) -> Option<SessionAttention> {
        let kept = self.monitors.attention.kept.lock();
        kept.judged
            .get(session)
            .map(|judged| judged.verdict.clone())
    }
}

/// When an answer is late. Nobody is late in the first minutes of a daemon.
pub(super) fn notice_deadline(
    noticed_at: Option<SystemTime>,
    started_at: Option<SystemTime>,
) -> SystemTime {
    let window = noticed_at.map(|at| at + NOTICE_ANSWER_WINDOW);
    let hold = started_at.map(|at| at + NOTICE_HOLD_AT_START);
    window.max(hold).unwrap_or(SystemTime::UNIX_EPOCH)
}

fn elapsed(since: Option<SystemTime>, now: SystemTime) -> Duration {
    now.duration_since(since.unwrap_or_else(golang::zero_time))
        .unwrap_or_default()
}

fn wait_check_text(
    checkpoint: Option<Checkpoint>,
    facts: &Facts,
    waited: Duration,
    answer: &str,
) -> String {
    let oldest = match &facts.background {
        Background::Reported(tasks) => oldest_task(tasks),
        Background::Unknown => None,
    };
    let (wait, age) = match oldest {
        Some(task) => (format!("task {}", task_name(task)), task.age.0),
        None => ("wait".into(), waited),
    };
    let silent = facts.since_model_request.map_or(waited, |age| age.0);
    let last = (checkpoint == Some(Checkpoint::Elapsed4h)).to_string();
    let values = [
        ("wait", &*wait),
        ("age", &*minutes_text(age)),
        ("silent", &*minutes_text(silent)),
        ("last", &*last),
        ("answer", answer),
    ];
    prompts::render_text("attention", "wait-check", &values)
}

/// The first of those that are equally old.
fn oldest_task(tasks: &[Task]) -> Option<&Task> {
    tasks.iter().rev().max_by_key(|task| task.age)
}

fn task_name(task: &Task) -> String {
    let names = [
        &task.description,
        &task.command,
        &task.name,
        &task.agent_type,
        &task.tool,
        &task.kind,
    ];
    let name = names.into_iter().find(|name| !name.is_empty());
    let name = quote(name.map(String::as_str).unwrap_or_default());
    match &*task.id {
        "" => name,
        id => format!("{name} ({id})"),
    }
}

fn checkpoint_age(checkpoint: Checkpoint) -> String {
    let step = ELAPSED_STEPS.iter().find(|(_, step)| *step == checkpoint);
    step.map_or_else(|| checkpoint.to_string(), |(after, _)| minutes_text(*after))
}

pub(super) fn minutes_text(d: Duration) -> String {
    let minutes = golang::round(d, Duration::from_mins(1)).as_secs() / 60;
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}
