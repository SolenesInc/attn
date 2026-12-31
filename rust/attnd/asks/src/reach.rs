//! Which asks an agent may read, amend and withdraw: its own, and those of the agents below it.

use std::io;
use std::sync::Arc;

use attn_asks::ask;
use attn_foundation::command::{CommandError, RefusalCode};
use attn_foundation::protocol::RefusedError;
use attn_foundation::who::{Actor, Address, Party};
use attn_garden::inbox::Message;
use attn_protocol::{
    AskCloseResult, AskGetMessage, AskListResult, AskReadMessage, AskShowResult, OverseenAsk,
    SessionID,
};
use attn_rt::bus::Event;
use attn_rt::golang::{quote, rfc3339_nano};
use attn_rt::receive::{Beside, From, Recovery, Rules, within_profile};
use attn_store::{Ask, Kind};
use uuid::Uuid;

use crate::asking::session_not_live;
use crate::prelude::*;
use attnd_base::asks::reading::{ShownAsk, some_text};
use attnd_base::daemon::facts::ASK_CLOSED;
use attnd_base::garden::notes::NewNote;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::handle_ask_get,
        Beside,
        within_profile(|_: &Daemon, _, _: &AskGetMessage| Box::pin(async { Ok(()) })),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    None,
    Held,
    Overseen,
    /// Another session of the bot that this one runs asked it.
    OfSameBot,
}

/// The mailboxes whose asks a session holds. A seed's is looked up when an ask is about it.
pub struct Held {
    session: SessionID,
    roles: Vec<Address>,
}

fn unreachable(id: &str) -> CommandError {
    CommandError::internal(
        "",
        io::Error::other(format!(
            "{id} is not an open ask of this session or of an agent it oversees, nor one that closed in the last day"
        )),
    )
}

#[methods]
impl Daemon {
    pub(super) async fn holds_inbox(&self, session: &str, of: &Address) -> bool {
        let holder = self.inbox_holder(of).await;
        holder.is_some_and(|holder| holder.id.as_str() == session)
    }

    pub(super) async fn asks_held_by(&self, session: &str) -> Held {
        Held {
            session: SessionID::new(session),
            roles: self.inbox_role_addresses(session).await,
        }
    }

    pub(super) async fn is_held(&self, held: &Held, to: &Address) -> bool {
        match to.as_tender_of() {
            Some(_) => self.holds_inbox(held.session.as_str(), to).await,
            None => held.roles.contains(to),
        }
    }

    pub(super) async fn ask_reach(&self, session: &str, held: &Held, asked: &ShownAsk) -> Reach {
        let own = Party::session(session);
        if self.is_held(held, &asked.stored.to).await {
            return Reach::Held;
        }
        let asker = self.asker_of(&asked.stored).await;
        if asker.as_ref() == Some(&own) {
            return Reach::Held;
        }
        if let Some(asker) = asker
            && !asked.profile.is_empty()
            && self
                .oversees(&asked.profile, Some(&own.actor()), &asker)
                .await
        {
            return Reach::Overseen;
        }
        Reach::None
    }

    /// Who asked, as far as anybody can tell now. None when the seed of the ask cannot be read.
    pub(super) async fn asker_of(&self, asked: &Ask) -> Option<Party> {
        let session = || Party::session(asked.session_id.as_str());
        if let Some(seed) = asked.to.as_tender_of() {
            let (seed, _) = self.read_seed(seed).await.ok()?;
            return Some(seed.tender.unwrap_or_else(session));
        }
        let member = asked.to.as_member().cloned();
        Some(member.map_or_else(session, Party::member))
    }

    async fn handle_ask_get(self: Arc<Self>, from: From<Self>, m: AskGetMessage) {
        let mut read = AskReadMessage {
            ask_id: m.ask_id,
            ..AskReadMessage::new()
        };
        let id = &read.ask_id;
        let shown = match self.store.for_profile(&from.profile).get_ask(id).await {
            Ok(stored) => self.read_ask(stored).await,
            Err(err) if err.is(Kind::AskGone) => {
                self.send_to_client(&from.client, &read);
                return;
            }
            Err(err) => Err(CommandError::internal("read ask", err)),
        };
        match shown {
            Ok(shown) if shown.shown_in(&from.profile) => read.ask = Some(shown.wire),
            Ok(_) => {}
            Err(err) => self.logf(&format!("asks: read {id}: {err}")),
        }
        self.send_to_client(&from.client, &read);
    }

    pub(super) async fn ask_list(&self, session: &str) -> Result<AskListResult, CommandError> {
        let live = match self.store.session_profile_id(session).await {
            Ok(profile) => {
                self.store
                    .for_profile(profile.as_str())
                    .session(session)
                    .await
            }
            Err(_) => None,
        };
        if live.is_none() {
            return Err(session_not_live(session));
        }
        let mut result = AskListResult {
            enabled: self.launched_with_asks(session).await,
            asks: Vec::new(),
            overseen: Vec::new(),
        };
        let held = self.asks_held_by(session).await;
        for asked in self.shown_asks().await {
            if asked.stored.reply.is_some() {
                continue;
            }
            match self.ask_reach(session, &held, &asked).await {
                Reach::Held => result.asks.push(asked.wire),
                Reach::Overseen => {
                    let asker = self.asker_of(&asked.stored).await.map(Party::actor);
                    result.overseen.push(OverseenAsk {
                        from: self.parties_now().await.actor(asker.as_ref()),
                        ask: asked.wire,
                    });
                }
                Reach::None | Reach::OfSameBot => {}
            }
        }
        Ok(result)
    }

    pub(super) async fn reachable_open_ask(
        &self,
        session: &str,
        id: &str,
    ) -> Result<(ShownAsk, Reach), CommandError> {
        let (shown, reach) = self.reachable_ask(session, id).await?;
        if reach == Reach::OfSameBot {
            return Err(unreachable(id));
        }
        if shown.stored.reply.is_some() {
            let refusal = format!(
                "{id} is no longer open; read what became of it with `{{attn ask show {id}}}`"
            );
            return Err(RefusedError::new(RefusalCode::WrongState.as_str(), refusal).into());
        }
        Ok((shown, reach))
    }

    async fn reachable_ask(
        &self,
        session: &str,
        id: &str,
    ) -> Result<(ShownAsk, Reach), CommandError> {
        let profile = self.store.session_profile_id(session).await;
        let store = self
            .store
            .for_profile(profile.map_err(|_| unreachable(id))?.as_str());
        let stored = store.get_ask(id.trim()).await;
        let shown = self.read_ask(stored.map_err(|_| unreachable(id))?).await?;
        let held = self.asks_held_by(session).await;
        let reach = self.ask_reach(session, &held, &shown).await;
        if reach != Reach::None {
            return Ok((shown, reach));
        }
        match self
            .same_bot_runs(session, shown.stored.session_id.as_str())
            .await
        {
            true => Ok((shown, Reach::OfSameBot)),
            false => Err(unreachable(id)),
        }
    }

    pub(super) async fn ask_show(
        &self,
        session: &str,
        id: &str,
    ) -> Result<AskShowResult, CommandError> {
        let (shown, reach) = self.reachable_ask(session, id).await?;
        let outcome = ask::outcome(&shown.wire)
            .map_err(|err| CommandError::internal("format ask outcome", io::Error::other(err)))?;
        let asker = self.asker_of(&shown.stored).await.map(Party::actor);
        Ok(AskShowResult {
            outcome: some_text(&outcome),
            from: self.parties_now().await.actor(asker.as_ref()),
            held: reach == Reach::Held,
            overseen: (reach == Reach::Overseen).then_some(true),
            markdown: shown.stored.markdown,
            ask: shown.wire,
        })
    }

    pub(super) async fn ask_close(
        &self,
        session: &str,
        id: &str,
        reason: &str,
    ) -> Result<AskCloseResult, CommandError> {
        let (shown, reach) = self.reachable_open_ask(session, id).await?;
        let id = shown.stored.id.clone();
        let reason = reason.trim();
        if reach == Reach::Overseen && reason.is_empty() {
            let refusal = format!(
                "{id} is not your ask. Say why you withdraw it, and attn tells its asker: {{attn ask close {id} -m \"<why>\"}}"
            );
            return Err(RefusedError::new(RefusalCode::InvalidInput.as_str(), refusal).into());
        }
        let store = self.store.for_profile(&shown.profile);
        store
            .close_ask(&id, vec![Event::new(ASK_CLOSED, &id)])
            .await
            .map_err(|err| CommandError::internal("close ask", err))?;
        if reach == Reach::Overseen {
            let by = self.party_of_session(session).await.actor();
            self.tell_withdrawn_ask(by, session, &shown.stored, reason)
                .await;
        }
        self.announce_closed_asks(std::slice::from_ref(&id)).await;
        Ok(AskCloseResult { id })
    }

    pub(super) async fn ask_list_in(&self, profile: &str) -> Result<AskListResult, CommandError> {
        if profile.is_empty() {
            return Err(CommandError::internal(
                "",
                io::Error::other("no profile selected"),
            ));
        }
        let asked = self.shown_asks().await.into_iter();
        let open = asked.filter(|asked| {
            asked.stored.reply.is_none()
                && asked.shown_in(profile)
                && !asked.stored.is_kept_from_user()
        });
        Ok(AskListResult {
            enabled: true,
            asks: open.map(|asked| asked.wire).collect(),
            overseen: Vec::new(),
        })
    }

    async fn open_ask_in(&self, profile: &str, id: &str) -> Result<ShownAsk, CommandError> {
        let unreachable = || {
            CommandError::internal(
                "",
                io::Error::other(format!("{id} is not an open ask in this profile")),
            )
        };
        let store = self.store.for_profile(profile);
        let stored = store.get_open_ask(id.trim()).await;
        let shown = self.read_ask(stored.map_err(|_| unreachable())?).await?;
        match shown.shown_in(profile) && !shown.stored.is_kept_from_user() {
            true => Ok(shown),
            false => Err(unreachable()),
        }
    }

    pub(super) async fn ask_show_in(
        &self,
        profile: &str,
        id: &str,
    ) -> Result<AskShowResult, CommandError> {
        let shown = self.open_ask_in(profile, id).await?;
        let asker = self.asker_of(&shown.stored).await.map(Party::actor);
        Ok(AskShowResult {
            from: self.parties_now().await.actor(asker.as_ref()),
            markdown: shown.stored.markdown,
            ask: shown.wire,
            ..AskShowResult::default()
        })
    }

    pub(super) async fn ask_close_in(
        &self,
        profile: &str,
        id: &str,
        reason: &str,
        by: Actor,
    ) -> Result<AskCloseResult, CommandError> {
        let shown = self.open_ask_in(profile, id).await?;
        let id = shown.stored.id.clone();
        let reason = reason.trim();
        if reason.is_empty() {
            let refusal =
                format!("say why you withdraw {id} in {{reason}}, and attn tells its asker");
            return Err(RefusedError::new(RefusalCode::InvalidInput.as_str(), refusal).into());
        }
        let store = self.store.for_profile(profile);
        store
            .close_ask(&id, vec![Event::new(ASK_CLOSED, &id)])
            .await
            .map_err(|err| CommandError::internal("close ask", err))?;
        self.tell_withdrawn_ask(by, "", &shown.stored, reason).await;
        self.announce_closed_asks(std::slice::from_ref(&id)).await;
        Ok(AskCloseResult { id })
    }

    async fn tell_withdrawn_ask(&self, by: Actor, overseer: &str, withdrawn: &Ask, reason: &str) {
        let name = self.parties_now().await.actor(Some(&by)).name;
        let id = &withdrawn.id;
        let text = format!(
            "{name} withdrew the ask {id} ({}) from the user, so no answer will come. Why: {reason}",
            quote(&withdrawn.subject)
        );
        if let Some(seed) = withdrawn.to.as_tender_of() {
            let note = NewNote {
                body: &text,
                kind: "",
                document: None,
                attention_requested: false,
                cause: SessionID::new(overseer),
            };
            let noted = self.append_seed_note(seed, Some(by.clone()), note);
            if let Err(err) = noted.await {
                self.logf(&format!(
                    "asks: noting the withdrawal of {id} on {seed}: {err}"
                ));
            }
        }
        let before_save = self.clock.now();
        let message = Message {
            id: Uuid::new_v4().to_string(),
            sender: Some(by),
            body: text,
            created_at: rfc3339_nano(self.clock.wall()),
            ..Message::default()
        };
        let to = self.reply_address(withdrawn).await;
        let item = message.id.clone();
        if let Err(err) = self.store.put_peer_message(message, &to).await {
            return self.logf(&format!(
                "asks: telling {to} that {id} was withdrawn: {err}"
            ));
        }
        self.deliver_saved_inbox(&to, &item, before_save).await;
    }
}
