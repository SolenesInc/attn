//! Which wait or ask a phone is told of, and in which words.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_asks::ask::{image_paths, plain, plain_paragraphs, questions};
use attn_claude_sdk::approvaljudge;
use attn_foundation::protocol::{AGENT_SHELL, timestamp_time};
use attn_foundation::statemarker;
use attn_harness::attention;
use attn_machine::courier;
use attn_protocol::{
    AskQuestion, ChatCallRow, ChatRowsMessage, MonitorLastAssistantMessage,
    MonitorLastAssistantResult, Session, SessionID, SessionKind, SessionState,
};
use attn_rt::CancelCtx;
use attn_rt::bus::Event;
use attn_rt::golang::parse_rfc3339;
use attn_session_monitor::{RuntimeCore, Settler};
use attn_store::HeldPhonePush;
use serde::Deserialize;

use crate::phone_push::Pushing;
use crate::phone_push_fit::{ASK, NEEDS_APPROVAL, RUN_FAILED, WAITING};
use crate::prelude::*;
use attnd_base::agents::courier::ChatRows;
use attnd_base::asks::reading::ShownAsk;
use attnd_base::crew::bot_turns::BotSaid;
use attnd_base::daemon::facts::{ASK_OPENED, ASK_PASSED, SESSION_STATE_CHANGED};
use attnd_base::monitor::calls::apply_committed_core;
use attnd_base::phones::phone_push_fit::{PushApproval, PushAsk, PushAskChoice, PushNote};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

// A push leaves 20 ms after the agent's reply, and the time of a state survives a restart: a wait 128 s old sent nothing
// after one, while a wait 3 s old was pushed again 73 ms after it, under the same collapse id, so the phone replaces the
// first notification (s-h6j4pq).
/// A push for a wait or an ask that began longer ago is dropped, so that a restart, or a consumer that fell behind, never
/// floods the phone with old news.
pub const FRESH_FOR: Duration = Duration::from_secs(2 * 60);

/// How much of a waiting text a push shows, and the longest whole ask that one carries for the user to dismiss.
const WAITING_TEXT_CHARS: usize = 300;

/// How many buttons Android shows under a notification.
const INLINE_CHOICES: usize = 3;

/// How long the words on such a button are at most.
const INLINE_CHOICE_CHARS: usize = 40;

const PARTIAL_COMMAND: &str = "Longer than shown: open attn to read all of it.";

#[derive(Clone, Default)]
pub struct PhoneNote {
    pub wire: PushNote,
    pub fresh_until: Option<SystemTime>,
    nothing_waits: bool,
    /// The wait that the note tells of. A session is pushed once for each.
    pub episode: String,
    /// The turn that the agent opened for the user.
    pub agent_turn: String,
    pub turn_opened_at: Option<SystemTime>,
    pub state_since: Option<SystemTime>,
    pub attention: bool,
    pub user_stop: bool,
    pub automations_queue: bool,
}

#[derive(Deserialize)]
struct ChatPage {
    #[serde(default)]
    rows: Vec<ChatCallRow>,
}

#[derive(Default)]
pub struct WaitingApproval {
    text: String,
    approval: Option<PushApproval>,
    nothing_waits: bool,
}

fn is_attention(kind: &str, agent_opened_turn: bool) -> bool {
    match kind {
        NEEDS_APPROVAL | ASK | RUN_FAILED => true,
        WAITING => agent_opened_turn,
        _ => false,
    }
}

fn session_episode(session: &Session) -> (String, Option<SystemTime>) {
    let opened = session.turn_opened_at.as_deref().unwrap_or_default();
    let since = &session.state_since[..];
    let began = match timestamp_time(opened) > timestamp_time(since) {
        true => opened,
        false => since,
    };
    (format!("{}@{began}", session.state), timestamp_time(began))
}

fn state_episode(episode: &str) -> &str {
    episode.split_once('#').map_or(episode, |(state, _)| state)
}

fn still_owed(held: &HeldPhonePush, core: &RuntimeCore) -> bool {
    let turn = &core.turn;
    let answered_since = core.last_user_run_at > held.state_since;
    turn.opened_at == held.turn_opened_at
        && !answered_since
        && (turn.opened_at > turn.settled_at || turn.settled_by == Some(Settler::Attn))
}

fn head(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.into();
    }
    let start: String = text.chars().take(limit - 1).collect();
    format!("{}…", start.trim())
}

fn last_paragraph_tail(text: &str, limit: usize) -> String {
    let text = text.trim();
    let text = text.rfind("\n\n").map_or(text, |at| text[at..].trim());
    let chars = text.chars().count();
    if chars <= limit {
        return text.into();
    }
    let end: String = text.chars().skip(chars - limit + 1).collect();
    format!("…{}", end.trim())
}

fn ask_metadata(shown: &ShownAsk) -> PushAsk {
    let mut asked = questions(&shown.wire.parts);
    let mut told = PushAsk {
        question_count: questions(&shown.wire.parts).count(),
        ..PushAsk::default()
    };
    match (asked.next(), told.question_count) {
        (None, _) => {
            if let Some(whole) = whole_ask(shown) {
                told.prompt = whole;
                told.inline_reply = true;
            }
        }
        (Some(question), 1) => {
            told.question_key = question.key.clone();
            told.question_kind = question.kind.as_str().to_owned();
            told.prompt = plain(&question.prompt).trim().into();
            let recommended = question.recommended.as_deref().unwrap_or_default();
            told.recommended = recommended.trim().into();
            let choices = question.choices.iter().map(|choice| PushAskChoice {
                label: choice.label.clone(),
                description: plain(choice.description.as_deref().unwrap_or_default())
                    .trim()
                    .into(),
            });
            told.choices = choices.collect();
            told.inline_reply = takes_inline_reply(shown, question);
        }
        _ => {}
    }
    told
}

fn answers_or_refers(shown: &ShownAsk) -> bool {
    let references = shown.wire.references.as_ref();
    shown.wire.re.is_some() || references.is_some_and(|references| !references.is_empty())
}

/// An ask that asks nothing, when its words are all of it and short enough to read in a push.
fn whole_ask(shown: &ShownAsk) -> Option<String> {
    if answers_or_refers(shown) {
        return None;
    }
    let mut paragraphs = Vec::new();
    for part in &shown.wire.parts {
        paragraphs.extend(plain_paragraphs(
            part.markdown.as_deref().unwrap_or_default(),
        )?);
    }
    let subject = plain(&shown.stored.subject);
    if paragraphs.len() > 1 && paragraphs[0] == subject.trim() {
        paragraphs.remove(0);
    }
    let text = paragraphs.join("\n\n");
    (text.chars().count() <= WAITING_TEXT_CHARS).then_some(text)
}

/// Whether the user has read all they need to answer the question in the notification.
fn takes_inline_reply(shown: &ShownAsk, question: &AskQuestion) -> bool {
    let empty = |text: &Option<String>| text.as_deref().unwrap_or_default().trim().is_empty();
    if shown.wire.stranded == Some(true)
        || answers_or_refers(shown)
        || !image_paths(&shown.wire.parts, &shown.stored.base_dir).is_empty()
        || !empty(&question.context)
        || !shown.wire.parts.iter().all(|part| empty(&part.markdown))
        || question.key.is_empty()
        || question.prompt.trim().is_empty()
    {
        return false;
    }
    match question.kind {
        attn_protocol::AskQuestionKind::Text => true,
        attn_protocol::AskQuestionKind::One => {
            (1..=INLINE_CHOICES).contains(&question.choices.len())
                && question.choices.iter().all(|choice| {
                    let label = choice.label.trim().chars().count();
                    (1..=INLINE_CHOICE_CHARS).contains(&label)
                })
        }
        _ => false,
    }
}

impl Pushing {
    /// What to tell of a fact. None when it needs no push, or began too long ago.
    pub(super) async fn phone_note(&mut self, ctx: &CancelCtx, event: &Event) -> Option<PhoneNote> {
        let note = match &event.name[..] {
            SESSION_STATE_CHANGED => self.waiting_note(ctx, event).await,
            ASK_OPENED | ASK_PASSED => self.d.ask_note(&event.name, &event.subject).await,
            _ => None,
        };
        note.filter(|note| Some(self.d.clock.wall()) < note.fresh_until)
    }

    fn unannounced_agent_turn(&self, session: &Session) -> (String, bool) {
        if session.turn_by_agent != Some(true) {
            return (String::new(), false);
        }
        let turn = session.turn_opened_at.clone().unwrap_or_default();
        let announced =
            !turn.is_empty() && self.pushed_agent_turn.get(session.id.as_str()) == Some(&turn);
        (turn, !announced)
    }

    async fn waiting_note(&mut self, ctx: &CancelCtx, event: &Event) -> Option<PhoneNote> {
        let id = &event.subject;
        let d = self.d.clone();
        let (session, core) = d.phone_push_session_for_event(event).await;
        let owed =
            session.filter(|session| session.turn_owed == Some(true) && !d.turn_snoozed(session));
        let Some(mut session) = owed else {
            self.pushed_episode.remove(id);
            self.pushed_agent_turn.remove(id);
            return None;
        };
        let core = core.unwrap_or_default();
        if d.carried_core(event).is_some()
            && let Some(live) = d.session_runtime_view(id).await
            && d.phone_push_turn_superseded(&core, &live.record.core)
        {
            return None;
        }
        let (agent_turn, unannounced) = self.unannounced_agent_turn(&session);
        let bot_chat = d.policy_of(id).bot;
        let mut said = BotSaid::default();
        if bot_chat {
            if d.bot_chat_seen(id) {
                return None;
            }
            said = d.bot_last_said(id).await;
            if session.state == SessionState::Idle
                && (said.line.is_empty() || said.asks || d.said_earlier(id, &said).await)
            {
                return None;
            }
        }
        let kind = match session.state {
            SessionState::WaitingInput if !said.asks && d.standalone_is_newest(id, &said).await => {
                WAITING
            }
            SessionState::WaitingInput if bot_chat || attention::run_failed(&core.state_reason) => {
                RUN_FAILED
            }
            SessionState::Idle if !core.failure.is_empty() => RUN_FAILED,
            SessionState::WaitingInput if !core.notification_stop => WAITING,
            SessionState::WaitingInput | SessionState::Idle if unannounced => WAITING,
            SessionState::Idle if bot_chat && (!said.rings_as.is_empty() || !core.silent) => {
                WAITING
            }
            SessionState::PendingApproval => NEEDS_APPROVAL,
            _ => return None,
        };
        let (mut episode, mut began) = session_episode(&session);
        if !said.rings_as.is_empty() && kind == WAITING {
            (episode, began) = (said.rings_as, said.at);
        }
        if self.pushed_episode.get(id) == Some(&episode) {
            return None;
        }
        let note = d.session_note(ctx, &mut session, kind, &episode).await;
        if note.nothing_waits || self.pushed_episode.get(id) == Some(&note.episode) {
            return None;
        }
        Some(PhoneNote {
            fresh_until: began.map(|began| began + FRESH_FOR),
            agent_turn,
            turn_opened_at: core.turn.opened_at,
            state_since: core.state_since,
            attention: is_attention(kind, unannounced),
            user_stop: core.user_stop,
            automations_queue: session.automations_queue == Some(true),
            ..note
        })
    }

    pub(super) async fn held_note(
        &self,
        ctx: &CancelCtx,
        held: &HeldPhonePush,
    ) -> Option<PhoneNote> {
        let d = &self.d;
        if [ASK_OPENED, ASK_PASSED].contains(&&held.fact[..]) {
            return d.ask_note(&held.fact, &held.subject).await;
        }
        let (session, core) = d.phone_push_session(&held.subject).await;
        let (mut session, core) = (session?, core?);
        if !d.held_session_valid(held, &session, &core) {
            return None;
        }
        let episode = state_episode(&held.episode);
        let note = d.session_note(ctx, &mut session, &held.kind, episode).await;
        if note.nothing_waits {
            return None;
        }
        let (agent_turn, unannounced) = self.unannounced_agent_turn(&session);
        Some(PhoneNote {
            agent_turn,
            attention: is_attention(&held.kind, unannounced),
            user_stop: core.user_stop,
            automations_queue: session.automations_queue == Some(true),
            ..note
        })
    }
}

#[methods]
impl Daemon {
    pub(super) fn held_session_valid(
        &self,
        held: &HeldPhonePush,
        session: &Session,
        core: &RuntimeCore,
    ) -> bool {
        if self.turn_snoozed(session) {
            return false;
        }
        match held.kind == NEEDS_APPROVAL {
            true => {
                let (episode, _) = session_episode(session);
                session.state == SessionState::PendingApproval
                    && state_episode(&held.episode) == episode
            }
            false => still_owed(held, core),
        }
    }

    pub(super) async fn phone_push_session(
        &self,
        id: &str,
    ) -> (Option<Session>, Option<RuntimeCore>) {
        self.phone_push_session_with(id, None).await
    }

    /// The session as it was when the fact was told, when the fact carries that.
    pub(super) async fn phone_push_session_for_event(
        &self,
        event: &Event,
    ) -> (Option<Session>, Option<RuntimeCore>) {
        self.phone_push_session_with(&event.subject, self.carried_core(event))
            .await
    }

    async fn phone_push_session_with(
        &self,
        id: &str,
        told: Option<RuntimeCore>,
    ) -> (Option<Session>, Option<RuntimeCore>) {
        let Some(mut session) = self
            .store
            .across_profiles("phone push note builder loads session by id")
            .session(id)
            .await
        else {
            return (None, None);
        };
        let core = match told {
            Some(core) => Some(core),
            None => self
                .session_runtime_view(id)
                .await
                .map(|view| view.record.core),
        };
        if let Some(core) = &core {
            apply_committed_core(&mut session, core);
        }
        let owes = session.turn_opened_at.is_some()
            && session.agent != AGENT_SHELL
            && self.bot_of_worker(id).await.is_none();
        session.turn_opened_at = session.turn_opened_at.filter(|_| owes);
        session.turn_owed = owes.then_some(true);
        session.automations_queue = self.in_automations_queue(id).await.then_some(true);
        (Some(session), core)
    }

    async fn in_automations_queue(&self, id: &str) -> bool {
        let chain = self.dispatches().await.chain(id);
        let root = chain.last().map_or(id, SessionID::as_str);
        self.session_in_automations_queue(root).await
    }

    fn turn_snoozed(&self, session: &Session) -> bool {
        let until = session.turn_snoozed_until.as_deref().unwrap_or_default();
        self.snoozing(parse_rfc3339(until))
    }

    /// Whether the turn that a fact tells of is over by now, or is another one.
    fn phone_push_turn_superseded(&self, told: &RuntimeCore, live: &RuntimeCore) -> bool {
        let (then, now) = (&told.turn, &live.turn);
        self.snoozing(now.snoozed_until)
            || now.opened_at > then.opened_at
            || live.last_user_run_at > told.state_since
            || now.settled_at > then.settled_at
                && now.opened_at <= now.settled_at
                && now.settled_by != Some(Settler::Attn)
            || told.state == SessionState::PendingApproval
                && live.state != SessionState::PendingApproval
    }

    async fn session_note(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &mut Session,
        kind: &str,
        episode: &str,
    ) -> PhoneNote {
        let is_chat = session.kind == SessionKind::Chat;
        let mut said = WaitingApproval::default();
        let (mut chat_reply, mut inline_reply) = (false, false);
        if kind == WAITING {
            said.text = match is_chat {
                true => head(
                    &self.chat_reply_line(ctx, session.id.as_str()).await,
                    WAITING_TEXT_CHARS,
                ),
                false => {
                    let last = self.last_assistant(ctx, session.id.as_str()).await;
                    last_paragraph_tail(&statemarker::strip(&last.text), WAITING_TEXT_CHARS)
                }
            };
            chat_reply = is_chat && !said.text.is_empty();
            inline_reply = self.session_takes_inline_reply(session).await;
        } else if kind == NEEDS_APPROVAL && is_chat {
            said = self.waiting_approval(ctx, session.id.as_str()).await;
            inline_reply = said.approval.is_some();
        }
        let call = said.approval.as_ref().map(|approval| &approval.call);
        PhoneNote {
            episode: call.map_or(episode.into(), |call| format!("{episode}#{call}")),
            nothing_waits: said.nothing_waits,
            wire: PushNote {
                id: format!("s:{}", session.id),
                profile_id: session.profile_id.to_string(),
                session_id: session.id.as_str().into(),
                title: self.phone_session_title(session).trim().into(),
                kind: kind.into(),
                text: said.text,
                approval: said.approval,
                chat_reply,
                inline_reply,
                ..PushNote::default()
            },
            ..PhoneNote::default()
        }
    }

    async fn waiting_approval(self: &Arc<Self>, ctx: &CancelCtx, session: &str) -> WaitingApproval {
        let rows = match self.waiting_rows(ctx, session).await {
            Ok(rows) => rows,
            Err(err) => {
                self.logf(&format!(
                    "phone push: reading the calls {session} waits on: {err}"
                ));
                return WaitingApproval::default();
            }
        };
        for row in rows {
            let waiting = row
                .approval
                .filter(|approval| approval.state == attn_protocol::ChatCallApprovalState::Waiting);
            let Some(waiting) = waiting.filter(|_| row._tag == "call") else {
                continue;
            };
            let subject = row.subject.unwrap_or_default();
            let mut approval = PushApproval {
                call: row.id,
                ..PushApproval::default()
            };
            if waiting.command.unwrap_or_default() != subject {
                approval.partial = true;
                return WaitingApproval {
                    text: format!("{subject}\n{PARTIAL_COMMAND}"),
                    approval: Some(approval),
                    nothing_waits: false,
                };
            }
            let choices = waiting.choices.unwrap_or_default();
            let pick = usize::try_from(waiting.pick.unwrap_or_default()).ok();
            if let Some(picked) = pick.and_then(|pick| choices.get(pick)) {
                let words = picked
                    .iter()
                    .map(|words| u32::try_from(*words).unwrap_or_default());
                let words: Vec<u32> = words.collect();
                let commands = waiting.commands.unwrap_or_default();
                approval.patterns = approvaljudge::patterns(&commands, &words);
            }
            let text = match subject.is_empty() {
                true => row.summary.unwrap_or_default(),
                false => subject,
            };
            return WaitingApproval {
                text: last_paragraph_tail(&text, WAITING_TEXT_CHARS),
                approval: Some(approval),
                nothing_waits: false,
            };
        }
        WaitingApproval {
            nothing_waits: true,
            ..WaitingApproval::default()
        }
    }

    async fn waiting_rows(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
    ) -> Result<Vec<ChatCallRow>, String> {
        let asked = ChatRowsMessage {
            session_id: SessionID::new(session),
            waiting: Some(true),
            ..ChatRowsMessage::new()
        };
        let read: ChatRows = self.call(ctx, asked).await.map_err(|err| err.to_string())?;
        let page = courier::inflate(&read.page)?;
        let page: ChatPage = serde_json::from_slice(&page).map_err(|err| err.to_string())?;
        Ok(page.rows)
    }

    /// Whether the session can take words that the user types in the notification.
    async fn session_takes_inline_reply(&self, session: &Session) -> bool {
        if self
            .store
            .for_profile(session.profile_id.as_str())
            .session_exit(session.id.as_str())
            .await
            .is_some()
        {
            return false;
        }
        if let Some(host) = session.host.as_deref().filter(|host| !host.is_empty())
            && self.outpost_conn(host).await.is_err()
        {
            return false;
        }
        !self.is_session_launching(session.id.as_str()).await
            && (session.kind == SessionKind::Chat
                || !self.primary_terminal(session.id.as_str()).await.is_empty())
    }

    /// A worker's question rings when it reaches the user, as its bot's question, and any other when it is asked.
    async fn ask_note(self: &Arc<Self>, fact: &str, id: &str) -> Option<PhoneNote> {
        let stored = match self
            .store
            .across_profiles("phone push ask note loads ask by id to resolve its profile")
            .get_ask(id)
            .await
        {
            Ok(stored) => stored,
            Err(err) => {
                self.logf(&format!("phone push: reading ask {id}: {err}"));
                return None;
            }
        };
        let shown = self.read_ask(stored).await.ok()?;
        let of_worker = !shown.stored.bot.is_empty();
        if of_worker != (fact == ASK_PASSED) {
            return None;
        }
        let (asker, since) = if of_worker {
            let bot = self.bot_named(&shown.profile, &shown.stored.bot).await.ok();
            let asker = bot.map(|bot| bot.session_id);
            let asker = asker.unwrap_or_else(|| shown.stored.session_id.as_str().into());
            (asker, &shown.stored.passed_at)
        } else {
            (
                shown.stored.session_id.as_str().into(),
                &shown.stored.created_at,
            )
        };
        let since = parse_rfc3339(since)?;
        if shown.profile.is_empty() || shown.stored.reply.is_some() {
            return None;
        }
        let mut title = shown.wire.seed_title.clone().unwrap_or_default();
        if let Some(mut session) = self.store.for_profile(&shown.profile).session(&asker).await {
            if self.turn_snoozed(&session) {
                return None;
            }
            title = self.phone_session_title(&mut session);
        }
        let told = ask_metadata(&shown);
        Some(PhoneNote {
            fresh_until: Some(since + FRESH_FOR),
            attention: true,
            wire: PushNote {
                id: format!("a:{id}"),
                profile_id: shown.profile.clone(),
                session_id: asker,
                title: title.trim().into(),
                kind: ASK.into(),
                text: plain(&shown.stored.subject).trim().into(),
                ask_id: id.into(),
                inline_reply: told.inline_reply,
                ask: Some(told),
                ..PushNote::default()
            },
            ..PhoneNote::default()
        })
    }

    async fn chat_reply_line(self: &Arc<Self>, ctx: &CancelCtx, session: &str) -> String {
        if self.policy_of(session).bot {
            return self.bot_last_said(session).await.line;
        }
        self.last_assistant(ctx, session)
            .await
            .first_line
            .unwrap_or_default()
    }

    async fn last_assistant(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
    ) -> MonitorLastAssistantResult {
        let asked = MonitorLastAssistantMessage {
            session_id: SessionID::new(session),
            ..MonitorLastAssistantMessage::new()
        };
        self.call(ctx, asked).await.unwrap_or_default()
    }
}
