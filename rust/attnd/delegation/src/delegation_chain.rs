use std::collections::HashSet;

use attn_documents::bot::Bot;
use attn_protocol::{Session, SessionID};
use attnd_base::garden::dispatches::BotChats;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// Whether the caller sent the target's agent, or one above it.
    pub async fn in_delegation_chain(&self, caller: &str, profile: &str, target: &str) -> bool {
        let dispatches = self.dispatches().await;
        let mut seen: HashSet<SessionID> = HashSet::new();
        let mut at = SessionID::new(target);
        while seen.insert(at.clone()) {
            let above = if let Some(above) = dispatches.records.dispatchers.get(&at) {
                let Some(dispatcher) = self.session_of_actor(above).await else {
                    return false;
                };
                if self
                    .store
                    .for_profile(profile)
                    .session(dispatcher.as_str())
                    .await
                    .is_none()
                {
                    return false;
                }
                dispatcher
            } else {
                let Some(started_by) = dispatches.started_by.get(&at).cloned() else {
                    return false;
                };
                if self
                    .store
                    .for_profile(profile)
                    .session_ledger_entry(started_by.as_str())
                    .await
                    .is_none()
                {
                    return false;
                }
                started_by
            };
            if above.as_str() == caller {
                return true;
            }
            at = above;
        }
        false
    }

    /// The bot whose worker the session is: the nearest one with a chat above it in its delegation chain.
    pub async fn bot_of_worker(&self, session: &str) -> Option<Bot> {
        let dispatches = self.dispatches().await;
        dispatches.parent(session)?;
        let profile = self
            .store
            .across_profiles("bot worker lookup resolves session profile from ledger")
            .session_ledger_entry(session)
            .await?
            .profile_id;
        let bots = self.bot_chats().await;
        dispatches
            .bot_of_worker(session, profile.as_str(), &bots)
            .cloned()
    }

    /// The seed that a bot started the worker for. None for a session that is no worker.
    pub async fn seed_of_worker(&self, session: &str) -> Option<String> {
        self.bot_of_worker(session).await?;
        self.dispatches().await.records.crowns.get(session).cloned()
    }

    /// The chat that hears of a bot's worker: the one that started it, or the bot's own when that is closed.
    pub async fn chat_above_worker(&self, worker: &str) -> Option<SessionID> {
        let bot = self.bot_of_worker(worker).await?;
        let bots = self.bot_chats().await;
        let above = self.dispatches().await.chat_above(worker, &bots)?;
        match self
            .store
            .for_profile(&bot.profile_id)
            .session(above.as_str())
            .await
        {
            Some(_) => Some(above),
            None => Some(SessionID::new(bot.session_id)),
        }
    }

    /// Whether the session is a worker that `above` started, or that a worker of `above` started.
    pub async fn is_worker_of(&self, session: &str, above: &str) -> bool {
        self.bot_of_worker(session).await.is_some()
            && self
                .dispatches()
                .await
                .chain(session)
                .iter()
                .any(|sender| sender.as_str() == above)
    }

    /// The bot's workers that are open.
    pub async fn open_workers_of(&self, bot: &Bot) -> Vec<SessionID> {
        let dispatches = self.dispatches().await;
        let bots = self.bot_chats().await;
        let open = self.store.for_profile(&bot.profile_id).sessions("").await;
        let of_bot = open.into_iter().filter(|session| {
            let of =
                dispatches.bot_of_worker(session.id.as_str(), session.profile_id.as_str(), &bots);
            of.is_some_and(|of| of.id == bot.id)
        });
        of_bot.map(|session| session.id).collect()
    }

    /// The open sessions that the chat started, and those that they started.
    pub async fn open_workers_below(&self, chat: &str) -> Vec<SessionID> {
        let Some(above) = self
            .store
            .across_profiles("open workers lookup reads chat session to find its profile")
            .session(chat)
            .await
        else {
            return Vec::new();
        };
        let dispatches = self.dispatches().await;
        let open = self
            .store
            .for_profile(above.profile_id.as_str())
            .sessions("")
            .await;
        let sessions = open.into_iter().map(|session| session.id);
        sessions
            .filter(|session| {
                dispatches
                    .chain(session.as_str())
                    .iter()
                    .any(|above| above.as_str() == chat)
            })
            .collect()
    }

    /// The bot whose workers the session starts: it is that bot's own chat, one of its routines', or a worker of it.
    pub async fn bot_it_starts_workers_for(&self, session: &str) -> Option<Bot> {
        match self.bot_running(session).await {
            Some(bot) => Some(bot),
            None => self.bot_of_worker(session).await,
        }
    }

    pub async fn starts_workers(&self, session: &str) -> bool {
        self.bot_it_starts_workers_for(session).await.is_some()
    }

    /// Names on each session the bot whose worker it is. A worker with no tile hides.
    pub async fn show_workers(&self, sessions: &mut [Session]) {
        let dispatches = self.dispatches().await;
        let sent = |session: &Session| dispatches.parent(session.id.as_str()).is_some();
        let bots = match sessions.iter().any(sent) {
            true => self.bot_chats().await,
            false => BotChats::default(),
        };
        for session in sessions {
            let bot =
                dispatches.bot_of_worker(session.id.as_str(), session.profile_id.as_str(), &bots);
            session.worker_of = bot.map(|bot| bot.id.clone());
            if session.worker_of.is_some()
                && matches!(
                    self.store
                        .for_profile(session.profile_id.as_str())
                        .session_placement(session.id.as_str())
                        .await,
                    Ok(None)
                )
            {
                session.hidden = Some(true);
            }
        }
    }

    pub async fn bot_chats(&self) -> BotChats {
        let bots = self.store.all_bots().await.unwrap_or_else(|err| {
            self.logf(&format!("bots: read every bot: {err}"));
            Vec::new()
        });
        let routines = self.store.every_routine_chat().await.unwrap_or_else(|err| {
            self.logf(&format!("bots: read every chat of a routine: {err}"));
            Vec::new()
        });
        BotChats::new(bots, routines)
    }
}
