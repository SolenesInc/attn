//! Tells of every new message with one event. A hint only says that a transcript may have more, and what is published is
//! what the transcript has after the session's position, so each message has one event also after a crash.

use std::sync::Arc;

use attn_foundation::crashpoint;
use attn_foundation::setting::CONVERSATION_SEARCH_ENABLED;
use attn_harness::Error;
use attn_harness::harness::{ConversationRef, Ending, Kind, SaidPages, TranscriptUnavailable};
use attn_protocol::{SessionID, SessionMessageDeliverMessage};
use attn_rt::bus::{Event, Handled, PreDrain};
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, pausepoint};
use attn_store::ChatLastRead;
use attn_transcript::transcript::{self, EventKind, EventPage, PageOptions};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::prelude::*;
use attnd_base::daemon::facts::SESSION_MESSAGE_ADDED;
use attnd_base::pausepoints::SESSION_MESSAGE_SENT_HOME;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;

const DELIVERY: &str = "session-messages-to-home";

const USER: &str = "user";

const AGENT: &str = "agent";

/// The messages of one page are saved in one transaction.
const PAGE_MESSAGES: usize = 200;

const CRASH_MESSAGES_READ: &str = "session-messages-read";

const CRASH_MESSAGES_SAVED: &str = "session-messages-saved";

/// The payload of `SESSION_MESSAGE_ADDED`.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct MessageAdded {
    pub cursor: String,
    pub at: String,
    pub who: String,
    pub text: String,
}

pub fn register(f: &mut Features) {
    f.consumer(
        DELIVERY,
        [SESSION_MESSAGE_ADDED],
        |_, _, _| async { PreDrain::Proceed },
        |d, ctx, event| async move { d.send_message_home(&ctx, &event).await },
    );
    f.commands.machine(false, Daemon::receive_session_message);
    f.step(Step::ReadNewMessages, |d, _| async move {
        d.read_all_new_messages(true);
        Ok(())
    });
    f.setting_changed([&CONVERSATION_SEARCH_ENABLED], |d, _| async move {
        d.read_all_new_messages(false);
    });
}

/// The pages of a session's conversation, as long as the session stays in it.
struct ConversationPages<'a> {
    daemon: &'a Daemon,
    ctx: &'a CancelCtx,
    conversation: ConversationRef,
}

impl SaidPages for ConversationPages<'_> {
    fn page<'a>(&'a self, cursor: &'a str) -> BoxFuture<'a, Result<EventPage, Error>> {
        Box::pin(async move {
            let of = &self.conversation;
            let options = PageOptions {
                forward: true,
                cursor,
                limit: PAGE_MESSAGES,
                said: true,
                ..PageOptions::default()
            };
            let conversations = self.daemon.conversations_of(of).await;
            let page = conversations.page(self.ctx, of, options).await?;
            let now = self.daemon.conversation_here(of.session.as_str()).await;
            match now.is_some_and(|now| now.id == of.id) {
                true => Ok(page),
                false => Err(TranscriptUnavailable.into()),
            }
        })
    }
}

fn lost_its_place(err: &Error) -> bool {
    matches!(
        attn_harness::cause::<transcript::Error>(&**err),
        Some(
            transcript::Error::InvalidCursor
                | transcript::Error::CursorMismatch
                | transcript::Error::CursorPastEnd
        )
    )
}

fn message_events(session: &str, page: EventPage) -> Vec<Event> {
    let messages = page.events.into_iter().map(|event| {
        let who = match event.kind {
            EventKind::User => USER,
            _ => AGENT,
        };
        let added = MessageAdded {
            cursor: event.cursor,
            at: event.timestamp,
            who: who.into(),
            text: event.text,
        };
        Event::with_payload(SESSION_MESSAGE_ADDED, session, &added)
    });
    messages.collect()
}

#[methods]
impl Daemon {
    pub fn tells_of_messages(&self) -> bool {
        self.on(&CONVERSATION_SEARCH_ENABLED)
    }

    /// The session's transcript may have new messages. Hints that come while one waits for its turn are the same read.
    pub fn messages_may_be_new(self: &Arc<Self>, session: &str) {
        if !self.tells_of_messages() || session.is_empty() {
            return;
        }
        let session = session.to_string();
        if !self
            .conversations
            .reads_waiting
            .lock()
            .insert(session.clone())
        {
            return;
        }
        let d = self.clone();
        self.go_held("readNewMessages", |_| async move {
            let turn = d.conversations.reading.lock(session.clone()).await;
            d.conversations.reads_waiting.lock().remove(&session);
            d.read_new_messages(&session).await;
            drop(turn);
        });
    }

    /// Returns once what the session's transcript has now is published.
    pub async fn read_messages_now(self: &Arc<Self>, session: &str) {
        if !self.tells_of_messages() {
            return;
        }
        let _turn = self.conversations.reading.lock(session.to_string()).await;
        self.read_new_messages(session).await;
    }

    async fn read_new_messages(self: &Arc<Self>, session: &str) {
        let Some(conversation) = self.conversation_here(session).await else {
            return;
        };
        let place = match self.kind_of(session).await {
            Kind::Chat => String::new(),
            _ if conversation.id.is_empty() => return,
            _ => conversation.id.clone(),
        };
        let pages = ConversationPages {
            daemon: self,
            ctx: self.life.ctx(),
            conversation,
        };
        match self.publish_new_messages(session, &place, &pages).await {
            Err(err) if attn_harness::cause::<TranscriptUnavailable>(&*err).is_none() => {
                self.logf(&format!("read new messages of session {session}: {err}"));
            }
            _ => {}
        }
    }

    async fn publish_new_messages(
        self: &Arc<Self>,
        session: &str,
        conversation: &str,
        pages: &dyn SaidPages,
    ) -> Result<(), Error> {
        let mut at = self.store.message_position(session, conversation).await?;
        loop {
            let page = match pages.page(&at).await {
                Err(err) if !at.is_empty() && lost_its_place(&err) => {
                    self.logf(&format!(
                        "read the messages of session {session} from the start: {err}"
                    ));
                    at.clear();
                    continue;
                }
                page => page?,
            };
            let (next, at_end) = (page.next_cursor.clone(), page.at_end);
            if next == at {
                return Ok(());
            }
            crashpoint::at(CRASH_MESSAGES_READ).await;
            let messages = message_events(session, page);
            let now = self.clock.wall();
            let any = !messages.is_empty();
            self.store
                .publish_messages(session, conversation, &next, messages, now)
                .await?;
            crashpoint::at(CRASH_MESSAGES_SAVED).await;
            if any {
                self.announce_committed().await;
            }
            if at_end {
                return Ok(());
            }
            at = next;
        }
    }

    /// Reads what was said while nobody listened, one session after the other. `started` also ends the chats whose last
    /// read did not succeed before attn stopped.
    fn read_all_new_messages(self: &Arc<Self>, started: bool) {
        let d = self.clone();
        self.go_held("readAllNewMessages", |_| async move {
            if d.tells_of_messages() {
                let store = d
                    .store
                    .across_profiles("reads the new messages of every open session");
                for session in store.sessions("").await {
                    d.read_messages_now(session.id.as_str()).await;
                }
            }
            if started {
                d.end_chats_with_a_last_read().await;
            }
        });
    }

    async fn end_chats_with_a_last_read(self: &Arc<Self>) {
        let owed = match self.store.chat_last_reads().await {
            Ok(owed) => owed,
            Err(err) => return self.logf(&format!("find the chats that owe a last read: {err}")),
        };
        for chat in owed {
            let session = &chat.session_id;
            let _lifecycle = self.lock_session_lifecycle(session).await;
            let open = self
                .store
                .across_profiles("checks whether a chat that owes a last read is open again")
                .session(session)
                .await;
            if open.is_some() {
                self.forget_last_read(session).await;
                continue;
            }
            let adapter = self.harnesses().adapter_of(&chat.harness, Kind::Chat);
            let ending = Ending {
                session: SessionID::new(session),
                profile: chat.profile_id,
                keeps_log: !chat.deletes_log,
                ..Ending::default()
            };
            adapter.end(self.life.ctx(), ending).await;
        }
    }

    /// Notes that a chat closes, so that its last read is not forgotten when attn stops before it.
    pub async fn owe_last_read(
        &self,
        session: &SessionID,
        harness: &str,
        profile: &str,
        deletes_log: bool,
    ) {
        if !self.tells_of_messages() {
            return;
        }
        let owed = ChatLastRead {
            session_id: session.to_string(),
            harness: harness.into(),
            profile_id: profile.into(),
            deletes_log,
        };
        if let Err(err) = self.store.owe_chat_last_read(owed).await {
            self.logf(&format!("note the last read of chat {session}: {err}"));
        }
    }

    pub async fn forget_last_read(&self, session: &str) {
        if let Err(err) = self.store.forget_chat_last_read(session).await {
            self.logf(&format!("forget the last read of chat {session}: {err}"));
        }
    }

    /// Reads the log of a chat that ended to its end. False when that failed, so that the log must stay.
    pub async fn read_last_messages(
        self: &Arc<Self>,
        session: &str,
        pages: &dyn SaidPages,
    ) -> bool {
        if self.tells_of_messages() {
            let _turn = self.conversations.reading.lock(session.to_string()).await;
            if let Err(err) = self.publish_new_messages(session, "", pages).await {
                self.logf(&format!(
                    "last read of chat {session}, whose log stays: {err}"
                ));
                return false;
            }
        }
        self.forget_last_read(session).await;
        true
    }

    /// An outpost's messages wait in its event log until the home has them.
    async fn send_message_home(self: &Arc<Self>, ctx: &CancelCtx, event: &Event) -> Handled {
        if self.enrollment_status().is_home() {
            return Handled::Done;
        }
        if let Err(err) = self.home_conn().await {
            return Handled::Retry(err.to_string());
        }
        let Ok(added) = event.decode::<MessageAdded>() else {
            self.logf(&format!("message event {} cannot be read", event.seq));
            return Handled::Done;
        };
        let message = SessionMessageDeliverMessage {
            session_id: SessionID::new(&event.subject),
            cursor: added.cursor,
            at: added.at,
            who: added.who,
            text: added.text,
            ..SessionMessageDeliverMessage::new()
        };
        match self.call::<_, Value>(ctx, message).await {
            Ok(_) => {
                pausepoint::at(SESSION_MESSAGE_SENT_HOME).await;
                Handled::Done
            }
            Err(err) => Handled::Retry(err.to_string()),
        }
    }

    async fn receive_session_message(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: SessionMessageDeliverMessage,
    ) -> Result<Value, PartError> {
        let session = m.session_id.as_str();
        let runs_there = self.session_host(session).await == self.origin_host(&ctx);
        if !self.tells_of_messages() || !runs_there {
            return Ok(json!({}));
        }
        let added = MessageAdded {
            cursor: m.cursor,
            at: m.at,
            who: m.who,
            text: m.text,
        };
        let sent = format!("{} {}", added.at, added.cursor);
        let event = Event::with_payload(SESSION_MESSAGE_ADDED, session, &added);
        let now = self.clock.wall();
        if self
            .store
            .receive_message(session, &sent, event, now)
            .await?
        {
            self.announce_committed().await;
        }
        Ok(json!({}))
    }
}
