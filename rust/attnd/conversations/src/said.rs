//! Saves what is said at the home, finds it, and deletes it when its days run out.

use std::fmt::Display;
use std::mem::take;
use std::sync::Arc;
use std::time::Duration;

use attn_asks::said_words;
use attn_foundation::command::{Caller, CommandError, RefusalCode, SessionSearchArgs, Then};
use attn_foundation::crashpoint;
use attn_foundation::setting::{CONVERSATION_SEARCH_DAYS, CONVERSATION_SEARCH_ENABLED};
use attn_machine::jobs::HandlerConfig;
use attn_protocol::{
    ConversationReadMessage, ConversationReadResultMessage, ConversationScope,
    ConversationSearchMessage, ConversationSearchResultMessage, ProfileErrorCode, ProfileID,
    ProfileRef, SaidMessage, SessionID, SessionSearchResult,
};
use attn_rt::bus::{Event, Handled, PreDrain};
use attn_rt::receive::{Beside, From, Recovery, Rules, own_view, within_profile};
use attn_rt::{CancelCtx, pausepoint};
use attn_store::{BestText, Kind, NewlySaid, SaidQuery, SessionLedgerScope};

use crate::prelude::*;
use crate::reporter::MessageAdded;
use crate::session_ledger::{LedgerProfile, LedgerRefusal, ledger_window};
use attnd_base::daemon::facts::SESSION_MESSAGE_ADDED;
use attnd_base::pausepoints::CONVERSATION_SEARCH_SAVING;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{Features, Runs};

const INDEX: &str = "conversation-search";

const CRASH_SAVED: &str = "conversation-search-saved";

const DELETE_OLD: &str = "conversation-search-delete-old";

const DELETE_OLD_EVERY: Duration = Duration::from_hours(1);

const SEARCH_OFF: &str = "conversation search is off, so attn saves nothing that is said";

const SHOWN_CONVERSATIONS: usize = 10;

pub fn register(f: &mut Features) {
    f.consumer(
        INDEX,
        [SESSION_MESSAGE_ADDED],
        |_, _, _| async { PreDrain::Proceed },
        |d, _, event| async move { d.save_message(&event).await },
    );
    f.cron(
        DELETE_OLD,
        Runs::AtHome,
        |_| Some(DELETE_OLD_EVERY),
        HandlerConfig::default(),
        |d, _, _| async move {
            let (now, days) = (d.clock.wall(), d.conversation_search_days());
            let deleted = d.store.said().delete_old(now, days).await;
            deleted.map_err(|err| err.to_string())?;
            Ok(String::new())
        },
    );
    f.catalog("session search", Daemon::run_session_search);
    f.commands.app(
        Daemon::answer_conversation_search,
        Beside,
        own_view(),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.app(
        Daemon::answer_conversation_read,
        Beside,
        within_profile(|d: &Daemon, profile, m: &ConversationReadMessage| {
            Box::pin(d.require_session_in_profile(profile, m.session_id.as_str()))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(|d, client, m, refusal| {
                let reply = ConversationReadResultMessage {
                    request_id: m.request_id.clone(),
                    error: Some(refusal.reason().into()),
                    ..ConversationReadResultMessage::new()
                };
                d.send_to_client(client, &reply);
            }),
            ..Rules::default()
        },
    );
}

#[methods]
impl Daemon {
    fn conversation_search_days(&self) -> u32 {
        let days = |text: &str| text.trim().parse().ok().filter(|days| *days > 0);
        days(&self.setting(&CONVERSATION_SEARCH_DAYS))
            .or_else(|| days(CONVERSATION_SEARCH_DAYS.default))
            .expect("the default is a number of days")
    }

    async fn save_message(self: &Arc<Self>, event: &Event) -> Handled {
        if !self.enrollment_status().is_home() || !self.on(&CONVERSATION_SEARCH_ENABLED) {
            return Handled::Done;
        }
        let Ok(added) = event.decode::<MessageAdded>() else {
            self.logf(&format!("message event {} cannot be read", event.seq));
            return Handled::Done;
        };
        let profile_id = match self.store.session_profile_id(&event.subject).await {
            Ok(profile) => profile,
            Err(err) if err.is(Kind::Profile(ProfileErrorCode::NotFound)) => return Handled::Done,
            Err(err) => return Handled::Retry(err.to_string()),
        };
        let said = NewlySaid {
            session_id: SessionID::new(&event.subject),
            profile_id,
            cursor: added.cursor,
            at: added.at,
            who: added.who,
            text: added.text,
        };
        pausepoint::at(CONVERSATION_SEARCH_SAVING).await;
        if let Err(err) = self.store.said().save(said).await {
            return Handled::Retry(err.to_string());
        }
        crashpoint::at(CRASH_SAVED).await;
        Handled::Done
    }

    async fn search_said(&self, query: SaidQuery) -> Result<SessionSearchResult, CommandError> {
        let said = self.store.said().search(query).await;
        let mut found = said.map_err(|err| CommandError::internal("search what was said", err))?;
        let found_in = found.conversations.iter_mut();
        let mut entries: Vec<_> = found_in.map(|of| take(&mut of.session)).collect();
        self.decorate_ledger_entries(&mut entries).await;
        for (conversation, entry) in found.conversations.iter_mut().zip(entries) {
            conversation.session = entry;
        }
        Ok(found)
    }

    async fn run_session_search(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SessionSearchArgs,
    ) -> Result<Then, CommandError> {
        if !self.on(&CONVERSATION_SEARCH_ENABLED) {
            return Err(CommandError::refuse(RefusalCode::SearchOff, SEARCH_OFF));
        }
        let scope = match (args.live, args.closed) {
            (true, true) => {
                return Err(CommandError::usage(
                    "{live} and {closed} ask for different sessions; pass one, or none for both",
                ));
            }
            (true, false) => SessionLedgerScope::Live,
            (false, true) => SessionLedgerScope::Closed,
            (false, false) => SessionLedgerScope::All,
        };
        let limit = match args.limit.map(usize::try_from) {
            None | Some(Ok(0)) => SHOWN_CONVERSATIONS,
            Some(Ok(limit)) => limit,
            Some(Err(_)) => {
                return Err(CommandError::usage(
                    "{limit} is how many conversations to answer with",
                ));
            }
        };
        let terms = said_words::terms(&args.query);
        if terms.is_empty() {
            return Err(CommandError::usage(
                "{query} has no word to find; give a letter or a digit",
            ));
        }
        let asked = ProfileRef::new(&args.profile);
        let profile = self.resolve_ledger_profile(&caller.profile, &asked, false);
        let profile_id = match profile.await.map_err(LedgerRefusal::into_command_error)? {
            LedgerProfile::Only(id) => id,
            LedgerProfile::Empty => return Then::answer(&SessionSearchResult::default()),
            LedgerProfile::All => unreachable!("default_all is false"),
        };
        let query = SaidQuery {
            terms,
            profile_id,
            scope,
            repository: args.repository.trim().into(),
            limit,
            ..SaidQuery::default()
        };
        Then::answer(&self.search_said(query).await?)
    }

    async fn find_for_app(
        &self,
        profile_id: ProfileID,
        m: ConversationSearchMessage,
    ) -> Result<SessionSearchResult, String> {
        if !self.on(&CONVERSATION_SEARCH_ENABLED) {
            return Err(SEARCH_OFF.into());
        }
        let (since, until) = ledger_window(&m.since, &m.until)?;
        let terms = said_words::terms(&m.query);
        if terms.is_empty() {
            return Ok(SessionSearchResult::default());
        }
        let query = SaidQuery {
            terms,
            profile_id,
            scope: match m.scope {
                ConversationScope::Live => SessionLedgerScope::Live,
                ConversationScope::Closed => SessionLedgerScope::Closed,
                ConversationScope::All => SessionLedgerScope::All,
                ConversationScope::Unrecognized(other) => {
                    return Err(format!("{other} is not a scope of sessions"));
                }
            },
            repository: m.repository.unwrap_or_default(),
            since,
            until,
            directory: m.directory.unwrap_or_default(),
            limit: usize::try_from(m.limit).unwrap_or_default(),
            best: BestText::Whole,
        };
        let found = self.search_said(query).await;
        found.map_err(|err| self.told_in_log("search", &err))
    }

    async fn read_for_app(
        &self,
        profile: ProfileID,
        m: ConversationReadMessage,
    ) -> Result<Vec<SaidMessage>, String> {
        if !self.on(&CONVERSATION_SEARCH_ENABLED) {
            return Err(SEARCH_OFF.into());
        }
        let terms = said_words::terms(&m.query.unwrap_or_default());
        let said = self.store.said();
        let read = said.conversation(m.session_id, profile, terms).await;
        read.map_err(|err| self.told_in_log("read", &err))
    }

    fn told_in_log(&self, doing: &str, err: &dyn Display) -> String {
        self.logf(&format!("conversation {doing} failed: {err}"));
        format!("attn could not {doing} what was said; daemon.log says why")
    }

    async fn answer_conversation_search(
        self: Arc<Self>,
        from: From<Self>,
        m: ConversationSearchMessage,
    ) {
        let request_id = m.request_id.clone();
        let found = self.find_for_app(ProfileID::new(&from.profile), m).await;
        let reply = ConversationSearchResultMessage {
            request_id,
            success: found.is_ok(),
            error: found.as_ref().err().cloned(),
            result: found.ok(),
            ..ConversationSearchResultMessage::new()
        };
        self.send_to_client(&from.client, &reply);
    }

    async fn answer_conversation_read(
        self: Arc<Self>,
        from: From<Self>,
        m: ConversationReadMessage,
    ) {
        let request_id = m.request_id.clone();
        let read = self.read_for_app(ProfileID::new(&from.profile), m).await;
        let reply = ConversationReadResultMessage {
            request_id,
            success: read.is_ok(),
            error: read.as_ref().err().cloned(),
            messages: read.unwrap_or_default(),
            ..ConversationReadResultMessage::new()
        };
        self.send_to_client(&from.client, &reply);
    }
}
