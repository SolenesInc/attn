//! What the user does with an ask: answers it, dismisses it, or follows up on it after it closed.

use std::io;
use std::sync::Arc;
use std::time::Duration;

use attn_asks::ask;
use attn_asks::ask::{ArtifactNames, MAX_ANSWER_BYTES, Sent};
use attn_documents::bot::Bot;
use attn_foundation::command::{CommandError, HandlerError, RefusalCode};
use attn_foundation::protocol::RefusedError;
use attn_foundation::sessionref::short;
use attn_foundation::setting::QUEUE_V2_ENABLED;
use attn_foundation::who::Address;
use attn_garden::garden::{NOTE_KIND_ANSWER, Note};
use attn_garden::inbox::{ASK_ANSWER, Item};
use attn_machine::jobs::{Failure, HandlerConfig, Job, encode};
use attn_protocol::go_values::NOTE_KIND_NOTE;
use attn_protocol::{
    AskAnswerMessage, AskAnswerResultMessage, AskDismissMessage, AskDismissResultMessage,
    AskFollowUpMessage, AskFollowUpResultMessage, AskReply, Attachment, AttachmentOwner,
    ProfileErrorCode, Session, SessionID, SessionState,
};
use attn_rt::CancelCtx;
use attn_rt::bus::Event;
use attn_rt::docstore::DocError;
use attn_rt::golang::quote;
use attn_rt::receive::{Denied, From, Holds, Recovery, Rules, in_order_beside, within_profile};
use attn_store::{ATTACHMENT_READY, Ask, Kind, NoteBeside, StoreError};
use attn_transcript::prompts::render_text;
use parking_lot::Mutex;
use serde_json::json;
use uuid::Uuid;

use crate::prelude::*;
use attnd_base::asks::answering::{AnswerError, Answerer};
use attnd_base::asks::reading::{ShownAsk, some_text};
use attnd_base::daemon::facts::ASK_CLOSED;
use attnd_base::garden::log::LogEntry;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{Features, Runs};

const FORGET: &str = "ask_replies_forget";

const EVERY: Duration = Duration::from_hours(1);

// Go's own number, unmeasured there too.
const TIMEOUT: Duration = Duration::from_mins(1);

const REPLY_SHOWN_FOR: Duration = Duration::from_hours(24);

const ANSWERED_KEY: &str = "ask-answered/";

const FOLLOW_UP_KEY: &str = "ask-follow-up/";

const FORGOTTEN: &str = "attn no longer keeps this ask, so it takes no follow-up";

const STILL_OPEN: &str = "this ask is still open; answer it instead";

const HAS_QUESTIONS: &str = "this ask has questions, so it takes an answer; it cannot be dismissed";

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::handle_ask_answer,
        Holds,
        within_profile(|d: &Daemon, profile, m: &AskAnswerMessage| {
            Box::pin(d.require_ask_in_profile(profile, &m.ask_id))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(|d, client, m, refusal| {
                d.send_to_client(
                    client,
                    &AskAnswerResultMessage {
                        request_id: m.request_id.clone(),
                        ask_id: m.ask_id.clone(),
                        error: Some(refusal.reason().into()),
                        ..AskAnswerResultMessage::new()
                    },
                );
            }),
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::handle_ask_dismiss,
        Holds,
        within_profile(|d: &Daemon, profile, m: &AskDismissMessage| {
            Box::pin(d.require_ask_in_profile(profile, &m.ask_id))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(|d, client, m, refusal| {
                d.send_to_client(
                    client,
                    &AskDismissResultMessage {
                        request_id: m.request_id.clone(),
                        ask_id: m.ask_id.clone(),
                        error: Some(refusal.reason().into()),
                        ..AskDismissResultMessage::new()
                    },
                );
            }),
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::handle_ask_follow_up,
        Holds,
        within_profile(|d: &Daemon, profile, m: &AskFollowUpMessage| {
            Box::pin(async move {
                let own = d.require_ask_in_profile(profile, &m.ask_id).await;
                own.map_err(|_| Denied {
                    reason: FORGOTTEN.into(),
                    refusal: None,
                })
            })
        }),
        Recovery::Served,
        Rules {
            refuses: Some(|d, client, m, refusal| {
                d.send_to_client(
                    client,
                    &AskFollowUpResultMessage {
                        request_id: m.request_id.clone(),
                        ask_id: m.ask_id.clone(),
                        error: Some(refusal.reason().into()),
                        ..AskFollowUpResultMessage::new()
                    },
                );
            }),
            ..Rules::default()
        },
    );
    let config = HandlerConfig {
        timeout: TIMEOUT,
        ..HandlerConfig::default()
    };
    f.cron(
        FORGET,
        Runs::AtHome,
        |_| Some(EVERY),
        config,
        Daemon::forget_ask_replies,
    );
}

fn answer_item_id(ask: &str, submission: &str) -> String {
    format!("ask-answer:{ask}:{submission}")
}

fn is_another_profiles(err: &StoreError) -> bool {
    err.is(Kind::Profile(ProfileErrorCode::CrossProfile))
}

#[methods]
impl Daemon {
    /// Runs what the user does with an ask in the order of the session that it reaches. When that session is on an
    /// outpost, the client goes on meanwhile.
    async fn in_order_of(
        self: &Arc<Self>,
        from: &From<Self>,
        session: Option<SessionID>,
        work: impl Future<Output = ()> + Send + 'static,
    ) {
        let session = session.unwrap_or_default();
        let session = session.as_str().trim();
        if self.session_place(session).await.outpost().is_empty() {
            return work.await;
        }
        let order = self.session_order(session);
        in_order_beside(&self.life, &from.client, &order, work).await;
    }

    async fn holder_of_reply(&self, stored: Result<Ask, StoreError>) -> Option<SessionID> {
        let to = self.reply_address(&stored.ok()?).await;
        Some(self.inbox_holder(&to).await?.id)
    }

    async fn handle_ask_answer(self: Arc<Self>, from: From<Self>, m: AskAnswerMessage) {
        let store = self.store.for_profile(&from.profile);
        let holder = self
            .holder_of_reply(store.get_open_ask(m.ask_id.trim()).await)
            .await;
        let (d, client, profile) = (self.clone(), from.client.clone(), from.profile.clone());
        let answering = async move {
            let mut result = AskAnswerResultMessage {
                request_id: m.request_id.clone(),
                ask_id: m.ask_id.clone(),
                ..AskAnswerResultMessage::new()
            };
            match d.answer_ask(&m, &profile, None).await {
                Ok(()) => result.success = true,
                Err(err) => {
                    d.logf(&format!("asks: answer to {} refused: {err}", m.ask_id));
                    result.error = Some(err.to_string());
                }
            }
            d.send_to_client(&client, &result);
        };
        self.in_order_of(&from, holder, answering).await;
    }

    /// Answers an ask for the user, or for a client.
    pub async fn answer_ask(
        self: &Arc<Self>,
        m: &AskAnswerMessage,
        profile: &str,
        client: Option<Answerer<'_>>,
    ) -> Result<(), AnswerError> {
        let id = m.ask_id.trim();
        let submission = m.answer_id.as_deref().unwrap_or_default().trim();
        let stored = match self.store.for_profile(profile).get_open_ask(id).await {
            Err(err) if err.is(Kind::AskNotOpen) => {
                return match self.is_already_answered(profile, id, submission).await {
                    true => Ok(()),
                    false => Err(AnswerError::Gone),
                };
            }
            Err(err) if is_another_profiles(&err) => return Err(AnswerError::Gone),
            Err(err) => return Err(CommandError::internal("read ask", err).into()),
            Ok(stored) => stored,
        };
        let shown = self.read_ask(stored).await?;
        if !shown.shown_in(profile) {
            return Err(AnswerError::Gone);
        }
        let to_chief = m.to_chief == Some(true);
        let to = self
            .answer_address(profile, &shown.stored, to_chief)
            .await?;
        self.commit_answer(profile, &shown, m, &to, client).await?;
        self.kick_inbox(&to);
        self.announce_committed().await;
        let holder = self
            .inbox_holder(&self.reply_address(&shown.stored).await)
            .await;
        self.hand_back_turn_of(holder.as_ref()).await;
        if !shown.stored.bot.is_empty() {
            self.settle_worker_questions(&shown.stored.bot);
        }
        Ok(())
    }

    /// Answers the question of the bot's worker for the user.
    pub(super) async fn answer_worker(
        self: &Arc<Self>,
        profile: &str,
        bot: &Bot,
        asked: Ask,
        answer: &str,
        reason: &str,
    ) -> Result<(), AnswerError> {
        if answer.len() > MAX_ANSWER_BYTES {
            let most = MAX_ANSWER_BYTES >> 10;
            return Err(AnswerError::Invalid(format!(
                "{{answer}} holds at most {most} KiB"
            )));
        }
        let shown = self.read_ask(asked).await?;
        let stored = &shown.stored;
        let to = self.answer_address(profile, stored, false).await?;
        let text = ask::answer_from_bot(&shown.wire, &bot.name, answer);
        let item = Item {
            id: Uuid::new_v4().to_string(),
            to: to.clone(),
            kind: ASK_ANSWER.into(),
            source: stored.id.clone(),
            text: self.addressed_text(stored, &to, &text).await,
            hint: String::new(),
            key: String::new(),
            notice: None,
        };
        let reply = AskReply {
            note: some_text(answer),
            answered_by: some_text(&bot.name),
            reason: some_text(reason),
            ..AskReply::default()
        };
        let note = Note {
            kind: NOTE_KIND_ANSWER.into(),
            body: text,
            author: Some(self.party_of_session(&bot.session_id).await.actor()),
            ..Note::default()
        };
        let held = self.asks.attachments.lock().await;
        let saved = self.save_reply(profile, stored, reply, Some(item), note);
        saved.await.map_err(|err| match err {
            SaveError::Taken => AnswerError::Gone,
            SaveError::Failed(err) => {
                CommandError::internal("save the answer", io::Error::other(err)).into()
            }
        })?;
        drop(held);
        self.kick_inbox(&to);
        self.announce_committed().await;
        let holder = self.inbox_holder(&self.reply_address(stored).await).await;
        self.hand_back_turn_of(holder.as_ref()).await;
        Ok(())
    }

    /// The user acted on what the session asked, so its turn is theirs no more, unless they are still to approve something.
    async fn hand_back_turn_of(self: &Arc<Self>, holder: Option<&Session>) {
        let Some(holder) = holder.filter(|holder| holder.state != SessionState::PendingApproval)
        else {
            return;
        };
        self.hand_back_turn(holder.id.as_str()).await;
    }

    /// Whether this very submission of the answer is saved, so that sending it again changes nothing.
    async fn is_already_answered(&self, profile: &str, ask: &str, submission: &str) -> bool {
        if submission.is_empty() {
            return false;
        }
        let Ok(stored) = self.store.for_profile(profile).get_ask(ask).await else {
            return false;
        };
        let item = answer_item_id(&stored.id, submission);
        match self.read_ask(stored).await {
            Ok(shown) if shown.shown_in(profile) => {
                matches!(self.store.inbox_item(&item).await, Ok(Some(_)))
            }
            _ => false,
        }
    }

    /// Saves the answer, the item that brings it to the agent and what the log keeps, all or nothing. It holds the
    /// attachments, so that no file of the answer goes before the answer has it.
    async fn commit_answer(
        &self,
        profile: &str,
        shown: &ShownAsk,
        m: &AskAnswerMessage,
        to: &Address,
        client: Option<Answerer<'_>>,
    ) -> Result<(), AnswerError> {
        let _held = self.asks.attachments.lock().await;
        let stored = &shown.stored;
        let id = &stored.id;
        let on_answers = m.answers.iter();
        let on_answers = on_answers.filter_map(|answer| answer.attachments.as_ref());
        let ids: Vec<&String> = m.attachments.iter().chain(on_answers).flatten().collect();
        let files = self.answer_files(profile, id, &ids).await?;
        let names = self.answer_artifact_names(profile, m).await;
        let shown_as = match client {
            Some(client) if !client.as_user => {
                self.parties_now().await.actor(Some(client.actor)).name
            }
            _ => String::new(),
        };
        let sent = || Sent {
            answers: &m.answers,
            note: m.note.as_deref().unwrap_or_default(),
            client: &shown_as,
            files: &files,
            seen: m.artifacts_seen.as_deref().unwrap_or_default(),
        };
        let text = ask::reply(&shown.wire, sent(), &names).map_err(AnswerError::Invalid)?;
        let submission = m.answer_id.as_deref().unwrap_or_default().trim();
        let mut item_id = Uuid::new_v4().to_string();
        if !submission.is_empty() {
            item_id = answer_item_id(id, submission);
            if self
                .store
                .inbox_item(&item_id)
                .await
                .map_err(|err| CommandError::internal("check ask answer", err))?
                .is_some()
            {
                return Ok(());
            }
        }
        let mut answer = Item {
            id: item_id,
            to: to.clone(),
            kind: ASK_ANSWER.into(),
            source: id.clone(),
            text: self.addressed_text(stored, to, &text).await,
            hint: String::new(),
            key: String::new(),
            notice: None,
        };
        let in_bot_chat = self.is_asked_in_bot_chat(stored, to).await;
        if in_bot_chat {
            answer.key = format!("{ANSWERED_KEY}{id}");
            answer.text = ask::reply_to_bot(&shown.wire, sent(), &names).map_err(|err| {
                CommandError::internal("format bot answer", io::Error::other(err))
            })?;
        }
        let reply = AskReply {
            answers: m.answers.clone(),
            note: m.note.clone(),
            attachments: Some(files.clone()).filter(|files| !files.is_empty()),
            answered_by: some_text(&shown_as),
            ..AskReply::default()
        };
        let note = Note {
            kind: NOTE_KIND_ANSWER.into(),
            body: text,
            author: client.map(|client| client.actor.clone()),
            ..Note::default()
        };
        let saved = self
            .save_reply(profile, stored, reply, Some(answer), note)
            .await;
        match saved {
            Err(SaveError::Taken) => {
                return match self.is_already_answered(profile, id, submission).await {
                    true => Ok(()),
                    false => Err(AnswerError::Gone),
                };
            }
            Err(SaveError::Failed(err)) => {
                return Err(
                    CommandError::internal("save the answer", io::Error::other(err)).into(),
                );
            }
            Ok(()) => {}
        }
        if in_bot_chat {
            self.user_acted_in_chat(stored.session_id.as_str()).await;
        }
        Ok(())
    }

    /// Closes the ask with a reply. The log of the seed that it is about keeps `note`.
    async fn save_reply(
        &self,
        profile: &str,
        stored: &Ask,
        reply: AskReply,
        item: Option<Item>,
        note: Note,
    ) -> Result<(), SaveError> {
        let store = self.store.for_profile(profile);
        let closed = vec![Event::new(ASK_CLOSED, &stored.id)];
        let Some(seed) = stored.to.as_tender_of() else {
            let at = self.clock.wall();
            let saved = store.reply_to_ask(&stored.id, reply, item, at, closed);
            return saved.await.map_err(SaveError::of);
        };
        let note = Note {
            seed: seed.into(),
            ..note
        };
        self.write_note_with(note, |beside| {
            let (reply, item, closed) = (reply.clone(), item.clone(), closed.clone());
            let store = &store;
            async move {
                let saved = store.reply_to_ask_with_note(&stored.id, reply, item, beside, closed);
                saved.await.map(drop)
            }
        })
        .await
    }

    /// Writes a note under a new id with what `commit` writes beside it. The kind of the store's own error stays known.
    async fn write_note_with<F>(
        &self,
        note: Note,
        commit: impl Fn(NoteBeside) -> F,
    ) -> Result<(), SaveError>
    where
        F: Future<Output = Result<(), StoreError>>,
    {
        let entry = LogEntry {
            note,
            attention_requested: false,
            cause: Default::default(),
        };
        let refused = Mutex::new(None);
        let written = self.mint_and_write_note(entry, |write, events, now| {
            let beside = NoteBeside {
                note: write.clone(),
                events,
                now,
            };
            let (writing, refused) = (commit(beside), &refused);
            async move {
                let Err(err) = writing.await else {
                    return Ok(());
                };
                if err.is(Kind::Conflict) {
                    return Err(DocError::Conflict(attn_rt::docstore::Conflict {
                        namespace: write.namespace,
                        collection: write.collection,
                        id: write.id,
                        expected: write.expected.unwrap_or_default(),
                        actual: None,
                    }));
                }
                let text = err.to_string();
                *refused.lock() = Some(err);
                Err(DocError::Other(text))
            }
        });
        let Err(err) = written.await else {
            return Ok(());
        };
        Err(match refused.into_inner() {
            Some(refused) => SaveError::of(refused),
            None => SaveError::Failed(err.to_string()),
        })
    }

    /// Whether a bot asked from its own chat and `to` is that chat.
    async fn is_asked_in_bot_chat(&self, asked: &Ask, to: &Address) -> bool {
        self.bot_of_session(asked.session_id.as_str())
            .await
            .is_some()
            && *to == asked.to
            && self.holds_inbox(asked.session_id.as_str(), to).await
    }

    async fn answer_artifact_names(&self, profile: &str, m: &AskAnswerMessage) -> ArtifactNames {
        let on_answers = m.answers.iter();
        let on_answers = on_answers.filter_map(|answer| answer.artifact.as_ref());
        let named: Vec<_> = (m.artifacts_seen.iter().flatten())
            .chain(on_answers)
            .collect();
        let store = self.store.for_profile(profile);
        let mut names = ArtifactNames::new();
        for seen in named {
            if let Ok(artifact) = store.artifact(&seen.artifact_id).await {
                names.insert(artifact.id, artifact.name);
            }
        }
        names
    }

    async fn answer_files(
        &self,
        profile: &str,
        ask: &str,
        ids: &[&String],
    ) -> Result<Vec<Attachment>, CommandError> {
        let store = self.store.for_profile(profile);
        let mut files = Vec::new();
        for id in ids {
            let held = store
                .attachment(id)
                .await
                .map_err(|err| CommandError::internal("read ask attachment", err))?;
            let ours = |of: &AttachmentOwner| {
                of.kind == attn_protocol::AttachmentOwnerKind::Ask && of.id == ask
            };
            let Some(held) = held.filter(|held| ours(&held.owner)) else {
                return Err(CommandError::internal(
                    "",
                    io::Error::other(format!("attachment {id} was not uploaded for this ask")),
                ));
            };
            if held.state != ATTACHMENT_READY {
                let name = quote(&held.attachment.name);
                return Err(CommandError::internal(
                    "",
                    io::Error::other(format!(
                        "attachment {id} ({name}) is {}, expected ready",
                        held.state
                    )),
                ));
            }
            files.push(held.attachment);
        }
        Ok(files)
    }

    async fn handle_ask_dismiss(self: Arc<Self>, from: From<Self>, m: AskDismissMessage) {
        let store = self.store.for_profile(&from.profile);
        let asked = store.get_open_ask(m.ask_id.trim()).await;
        let asker = asked.ok().map(|asked| asked.session_id);
        let (d, client, profile) = (self.clone(), from.client.clone(), from.profile.clone());
        let dismissing = async move {
            let mut result = AskDismissResultMessage {
                request_id: m.request_id,
                ask_id: m.ask_id,
                ..AskDismissResultMessage::new()
            };
            match d.dismiss_ask(&result.ask_id, &profile).await {
                Ok(()) => result.success = true,
                Err(err) => {
                    d.logf(&format!(
                        "asks: dismissing {} refused: {err}",
                        result.ask_id
                    ));
                    result.error = Some(err.to_string());
                }
            }
            d.send_to_client(&client, &result);
        };
        self.in_order_of(&from, asker, dismissing).await;
    }

    pub async fn dismiss_ask(self: &Arc<Self>, id: &str, profile: &str) -> Result<(), AnswerError> {
        let stored = match self.store.for_profile(profile).get_ask(id.trim()).await {
            Err(err) if err.is(Kind::AskGone) || is_another_profiles(&err) => {
                return Err(AnswerError::Gone);
            }
            Err(err) => return Err(CommandError::internal("read ask", err).into()),
            Ok(stored) => stored,
        };
        let shown = self.read_ask(stored).await?;
        if !shown.shown_in(profile) {
            return Err(AnswerError::Gone);
        }
        match &shown.stored.reply {
            Some(reply) if reply.dismissed == Some(true) => return Ok(()),
            Some(_) => return Err(AnswerError::Gone),
            None if ask::awaits_answer(&shown.wire.parts) => {
                return Err(AnswerError::Invalid(HAS_QUESTIONS.into()));
            }
            None => {}
        }
        self.commit_dismissal(profile, &shown).await?;
        self.announce_committed().await;
        self.settle_dismissed_asker(profile, shown.stored.session_id.as_str())
            .await;
        Ok(())
    }

    async fn commit_dismissal(&self, profile: &str, shown: &ShownAsk) -> Result<(), AnswerError> {
        let _held = self.asks.attachments.lock().await;
        let reply = AskReply {
            dismissed: Some(true),
            ..AskReply::default()
        };
        let note = Note {
            kind: NOTE_KIND_NOTE.into(),
            body: ask::dismissed(&shown.wire),
            ..Note::default()
        };
        let saved = self
            .save_reply(profile, &shown.stored, reply, None, note)
            .await;
        saved.map_err(|err| match err {
            SaveError::Taken => AnswerError::Gone,
            SaveError::Failed(err) => {
                CommandError::internal("save the dismissal", io::Error::other(err)).into()
            }
        })
    }

    async fn settle_dismissed_asker(self: &Arc<Self>, profile: &str, asker: &str) {
        if self.on(&QUEUE_V2_ENABLED) {
            return;
        }
        let store = self.store.for_profile(profile);
        let session = store.session(asker).await;
        if !session.is_some_and(|session| session.state != SessionState::PendingApproval) {
            return;
        }
        match store.open_asks_from(asker).await {
            Err(err) => {
                return self.logf(&format!(
                    "asks: reading the other open asks of {asker}: {err}"
                ));
            }
            Ok(open) if !open.is_empty() => return,
            Ok(_) => {}
        }
        if let Err(err) = self.monitor_command(asker, "settle", None, "").await {
            self.logf(&format!(
                "asks: settling {asker} after its ask was dismissed: {err}"
            ));
        }
    }

    async fn handle_ask_follow_up(self: Arc<Self>, from: From<Self>, m: AskFollowUpMessage) {
        let store = self.store.for_profile(&from.profile);
        let holder = self
            .holder_of_reply(store.get_ask(m.ask_id.trim()).await)
            .await;
        let (d, client, profile) = (self.clone(), from.client.clone(), from.profile.clone());
        let following_up = async move {
            let mut result = AskFollowUpResultMessage {
                request_id: m.request_id.clone(),
                ask_id: m.ask_id.clone(),
                ..AskFollowUpResultMessage::new()
            };
            match d.follow_up_ask(&m, &profile).await {
                Ok(holder) => {
                    result.success = true;
                    result.holder = holder.map(|holder| holder.id);
                }
                Err(err) => {
                    d.logf(&format!("asks: follow-up to {} refused: {err}", m.ask_id));
                    result.error = Some(err.to_string());
                }
            }
            d.send_to_client(&client, &result);
        };
        self.in_order_of(&from, holder, following_up).await;
    }

    /// The session that gets the follow-up, when one reads that mailbox now.
    async fn follow_up_ask(
        self: &Arc<Self>,
        m: &AskFollowUpMessage,
        profile: &str,
    ) -> Result<Option<Session>, HandlerError> {
        let id = m.ask_id.trim();
        let stored = match self.store.for_profile(profile).get_ask(id).await {
            Err(err) if err.is(Kind::AskGone) || is_another_profiles(&err) => {
                return Err(FORGOTTEN.into());
            }
            stored => stored?,
        };
        let shown = self.read_ask(stored).await?;
        if !shown.shown_in(profile) {
            return Err(FORGOTTEN.into());
        }
        let stored = &shown.stored;
        if stored.reply.is_none() {
            return Err(STILL_OPEN.into());
        }
        let mut item_id = Uuid::new_v4().to_string();
        let submission = m.follow_up_id.as_deref().unwrap_or_default();
        if !submission.is_empty() {
            item_id = format!("ask-follow-up:{}:{submission}", stored.id);
            if let Some(prior) = self.store.inbox_item(&item_id).await? {
                return Ok(self.inbox_holder(&prior.item.to).await);
            }
        }
        let to_chief = m.to_chief == Some(true);
        let to = self.answer_address(profile, stored, to_chief).await?;
        let text = ask::follow_up(&shown.wire, &m.text)?;
        let mut follow_up = Item {
            to: to.clone(),
            kind: ASK_ANSWER.into(),
            source: stored.id.clone(),
            text: self.addressed_text(stored, &to, &text).await,
            id: item_id,
            hint: String::new(),
            key: String::new(),
            notice: None,
        };
        let in_bot_chat = self.is_asked_in_bot_chat(stored, &to).await;
        if in_bot_chat {
            ask::follow_up_to_bot(&stored.subject, &m.text)?;
            follow_up.key = format!("{FOLLOW_UP_KEY}{}", follow_up.id);
            follow_up.text = m.text.trim().into();
        }
        match self.save_follow_up(stored, follow_up, text).await {
            Err(SaveError::Taken) => return Ok(self.inbox_holder(&to).await),
            Err(SaveError::Failed(err)) => {
                return Err(format!("save the follow-up: {err}").into());
            }
            Ok(()) => {}
        }
        if in_bot_chat {
            self.user_acted_in_chat(stored.session_id.as_str()).await;
        }
        self.kick_inbox(&to);
        let holder = self.inbox_holder(&to).await;
        if to == self.reply_address(stored).await {
            self.hand_back_turn_of(holder.as_ref()).await;
        }
        Ok(holder)
    }

    async fn save_follow_up(
        &self,
        stored: &Ask,
        item: Item,
        note: String,
    ) -> Result<(), SaveError> {
        let Some(seed) = stored.to.as_tender_of() else {
            let saved = self.store.put_new_inbox(item, self.clock.wall());
            return saved.await.map_err(SaveError::of);
        };
        let note = Note {
            seed: seed.into(),
            kind: NOTE_KIND_ANSWER.into(),
            body: note,
            ..Note::default()
        };
        self.write_note_with(note, |beside| {
            let item = item.clone();
            async move { self.store.put_inbox_with_note(item, beside).await.map(drop) }
        })
        .await
    }

    async fn answer_address(
        &self,
        profile: &str,
        stored: &Ask,
        to_chief: bool,
    ) -> Result<Address, CommandError> {
        if !to_chief {
            return Ok(self.reply_address(stored).await);
        }
        let id = &stored.id;
        let refused = |text| Err(RefusedError::new(RefusalCode::WrongState.as_str(), text).into());
        if self.why_stranded(stored, "").await.is_none() {
            let taker = self.ask_taker(stored).await;
            return refused(format!(
                "{id} is not stranded: {taker} takes the answer, so send it there instead of to the Chief"
            ));
        }
        let Some(chief) = self.chief_party(profile).await else {
            return refused(format!(
                "this profile has no Chief to take the answer to {id}"
            ));
        };
        let to = chief.clone().address();
        if self.inbox_holder(&to).await.is_none() {
            self.require_member_harness(&chief)
                .await
                .map_err(|err| err.0)?;
        }
        Ok(to)
    }

    async fn ask_taker(&self, stored: &Ask) -> String {
        let to = self.reply_address(stored).await;
        match self.addressee_name(&to).await {
            Some(name) => name,
            None => format!(
                "the tender of {}, whom an answer wakes from its wait",
                stored.to.as_tender_of().unwrap_or_default()
            ),
        }
    }

    async fn asker_name(&self, profile: &str, session: &str) -> String {
        let store = self.store.for_profile(profile);
        let entry = store.session_ledger_entry(session).await;
        let label = entry.map(|entry| entry.label).unwrap_or_default();
        if !label.is_empty() && store.session(session).await.is_none() {
            return format!("{label} (session {})", short(session));
        }
        let party = self.party_of_session(session).await;
        self.parties_now().await.view(&party).name
    }

    /// The text as its reader gets it: the Chief, who did not ask, also reads who did and why it came to them.
    async fn addressed_text(&self, stored: &Ask, to: &Address, text: &str) -> String {
        if *to == self.reply_address(stored).await {
            return text.into();
        }
        let asker = stored.session_id.as_str();
        let profile = self.store.session_profile_id(asker).await;
        let asker = self
            .asker_name(profile.unwrap_or_default().as_str(), asker)
            .await;
        let why = self.why_stranded(stored, "").await.unwrap_or_default();
        let mut title = None;
        let seed = stored.to.as_tender_of();
        if let Some(seed) = seed
            && let Ok((seed, _)) = self.read_seed(seed).await
        {
            title = Some(quote(&seed.title));
        }
        let mut values = vec![("asker", &asker[..]), ("why", &why), ("answer", text)];
        values.extend(seed.map(|seed| ("seed_id", seed)));
        values.extend(title.as_deref().map(|title| ("seed_title", title)));
        render_text("ask", "to-chief", &values)
    }

    async fn forget_ask_replies(self: Arc<Self>, _: CancelCtx, _: Job) -> Result<String, Failure> {
        let cutoff = self.clock.wall() - REPLY_SHOWN_FOR;
        let forgotten = self.store.forget_replies_before(cutoff, ASK_CLOSED).await;
        let ids = forgotten.map_err(|err| format!("forgetting ask replies: {err}"))?;
        self.cleanup_closed_asks(&ids).await;
        self.announce_committed().await;
        encode(&json!({"forgotten": ids.len()}))
    }

    pub async fn cleanup_closed_asks(&self, ids: &[String]) {
        if ids.is_empty() {
            return;
        }
        self.forget_ask_images(ids).await;
        self.remove_discarded_ask_files(ids).await;
    }

    pub async fn announce_closed_asks(&self, ids: &[String]) {
        if ids.is_empty() {
            return;
        }
        self.cleanup_closed_asks(ids).await;
        self.announce_committed().await;
    }
}

pub enum SaveError {
    /// Somebody closed the ask first, or this submission is saved already.
    Taken,
    Failed(String),
}

impl SaveError {
    pub fn of(err: StoreError) -> SaveError {
        match err.is(Kind::AskNotOpen) || err.is(Kind::InboxItemExists) {
            true => SaveError::Taken,
            false => SaveError::Failed(err.to_string()),
        }
    }
}
