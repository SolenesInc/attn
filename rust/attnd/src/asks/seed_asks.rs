//! The asks that hold a seed or a session: what they refuse, and what becomes of them when the seed closes.

use std::fmt;

use attn_foundation::command::HandlerError;
use attn_foundation::protocol::RefusedError;
use attn_foundation::who::{Actor, Address};
use attn_garden::garden::{Seed, Verb};
use attn_garden::inbox::{Item, NOTICE};
use attn_protocol::go_values::{REFUSAL_WRONG_STATE, STATUS_HARVESTED};
use attn_protocol::{SeedClosedAsk, SeedOpenAsk};
use attn_rt::golang::quote;
use attn_store::{Ask, StoreError};
use uuid::Uuid;

use super::reading::awaits_answer;
use crate::daemon::Daemon;
use crate::daemon::facts::ASK_CLOSED;

const WITHDRAWN_SOURCE: &str = "ask-withdrawn";

/// Stands behind the refusal to let go of a seed that an open ask is about.
#[derive(Debug)]
pub struct OpenAsksError;

impl fmt::Display for OpenAsksError {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str("the seed has open asks")
    }
}

impl std::error::Error for OpenAsksError {}

/// Whether the session has to stay for the ask: its answer comes to the session itself, or to the seed it tends.
async fn holds_its_session(asked: &Ask) -> bool {
    asked.reply.is_none() && (asked.to.as_session().is_some() || awaits_answer(asked).await)
}

fn named(asks: &[Ask]) -> String {
    let named = asks.iter().map(|asked| {
        let (id, subject) = (&asked.id, quote(&asked.subject));
        match asked.to.as_tender_of() {
            Some(seed) => format!("{id} ({subject}, about {seed})"),
            None => format!("{id} ({subject})"),
        }
    });
    named.collect::<Vec<String>>().join(", ")
}

async fn undismissed_note(asks: &[Ask]) -> String {
    let mut ids = Vec::new();
    for asked in asks {
        if !awaits_answer(asked).await {
            ids.push(&asked.id[..]);
        }
    }
    if ids.is_empty() {
        return String::new();
    }
    format!(
        ". The user has yet to dismiss {}, which needs no answer and goes away with this session",
        ids.join(", ")
    )
}

impl Daemon {
    pub async fn seed_open_asks(&self, seed: &str) -> Vec<SeedOpenAsk> {
        let asks = self.store.open_asks_to(&Address::tender_of(seed)).await;
        let asks = asks.unwrap_or_else(|err| {
            self.logf(&format!("asks: reading the open asks about {seed}: {err}"));
            Vec::new()
        });
        let mut open = Vec::with_capacity(asks.len());
        for asked in asks {
            open.push(SeedOpenAsk {
                needs_no_answer: (!awaits_answer(&asked).await).then_some(true),
                id: asked.id,
                subject: asked.subject,
                created_at: asked.created_at,
            });
        }
        open
    }

    /// `then` is what the caller wanted to do with the seed.
    pub async fn refuse_release_with_open_asks(
        &self,
        seed: &str,
        then: &str,
    ) -> Result<(), HandlerError> {
        let open = self.store.open_asks_to(&Address::tender_of(seed)).await;
        let open = open.map_err(|err| format!("reading the open asks about {seed}: {err}"))?;
        let mut asks = Vec::new();
        let mut reads = Vec::new();
        for asked in open {
            if awaits_answer(&asked).await {
                asks.push(format!("{} ({})", asked.id, quote(&asked.subject)));
                reads.push(format!("`{{attn ask show {}}}`", asked.id));
            }
        }
        if asks.is_empty() {
            return Ok(());
        }
        let mut refusal = format!(
            "{seed} has {} open ask(s) to the user: {}. Read what each asks with {} before you choose. If the answer still matters, end your turn, and {then} after you act on the answer, which comes to whoever tends the seed. If the answer no longer matters, withdraw the ask with `{{attn ask close <id>}}`, then {then}",
            asks.len(),
            asks.join(", "),
            reads.join(", ")
        );
        if then == Verb::Harvest.as_str() {
            refusal += &format!(". If you do not tend the seed, `{{attn seed tend {seed}}}` first");
        }
        Err(RefusedError::new(REFUSAL_WRONG_STATE, refusal)
            .because(OpenAsksError)
            .into())
    }

    pub async fn has_unanswered_asks(&self, session: &str) -> bool {
        let held = self.open_unanswered_asks_held_by(session).await;
        held.map(|held| !held.is_empty()).unwrap_or_else(|err| {
            self.logf(&format!("asks: reading open asks of {session}: {err}"));
            true
        })
    }

    pub async fn open_unanswered_asks_held_by(
        &self,
        session: &str,
    ) -> Result<Vec<Ask>, StoreError> {
        let mut unanswered = Vec::new();
        if session.is_empty() {
            return Ok(unanswered);
        }
        let asks = self.store.open_asks().await?;
        let held = self.asks_held_by(session).await;
        for asked in asks {
            if awaits_answer(&asked).await && self.is_held(&held, &asked.to).await {
                unanswered.push(asked);
            }
        }
        Ok(unanswered)
    }

    /// The asks that need the session to stay open.
    async fn asks_holding(&self, session: &str) -> Result<Vec<Ask>, HandlerError> {
        let stored = self.store.asks().await;
        let stored = stored.map_err(|err| format!("reading the open asks of {session}: {err}"))?;
        let held = self.asks_held_by(session).await;
        let mut holding = Vec::new();
        for asked in stored {
            if holds_its_session(&asked).await && self.is_held(&held, &asked.to).await {
                holding.push(asked);
            }
        }
        Ok(holding)
    }

    pub async fn refuse_closing_wait_with_held_asks(
        &self,
        session: &str,
        seed: &str,
    ) -> Result<(), HandlerError> {
        let open = self.asks_holding(session).await?;
        if open.is_empty() {
            return Ok(());
        }
        let refusal = format!(
            "this session has {} open ask(s) to the user: {}. A session that waits on the user stays open, so the user can find it: end your turn, and attn types the answer into this conversation. If the user told you to close and the ask is about {seed}, run `{{attn seed wait {seed} -m \"…\" --in <duration> --stay}}`, then `{{attn agent close --self -m \"…\"}}`{}",
            open.len(),
            named(&open),
            undismissed_note(&open).await
        );
        Err(RefusedError::new(REFUSAL_WRONG_STATE, refusal).into())
    }

    #[expect(dead_code, reason = "no agent closes its own session yet")]
    pub async fn refuse_stranding_self_close(&self, session: &str) -> Result<(), HandlerError> {
        let mut stranded = Vec::new();
        for asked in self.asks_holding(session).await? {
            if self.why_stranded(&asked, session).await.is_some() {
                stranded.push(asked);
            }
        }
        if stranded.is_empty() {
            return Ok(());
        }
        let refusal = format!(
            "closing this session leaves {} open ask(s) to the user with no agent to take the answer: {}. A session that waits on the user stays open, so the user can find it: end your turn, and attn types the answer into this conversation. Withdraw an ask that no longer matters with `{{attn ask close <id>}}`{}",
            stranded.len(),
            named(&stranded),
            undismissed_note(&stranded).await
        );
        Err(RefusedError::new(REFUSAL_WRONG_STATE, refusal).into())
    }

    /// Withdraws the asks about a seed that closed. A harvested seed keeps those that need no answer, and a bot keeps
    /// what was answered in its chat.
    pub async fn close_seed_asks(&self, seed: &Seed, by: Option<&Actor>) -> Vec<SeedClosedAsk> {
        let to = Address::tender_of(&seed.id);
        let stored = match self.store.asks_to(&to).await {
            Ok(asks) => asks,
            Err(err) => {
                self.logf(&format!("asks: reading the asks to {to}: {err}"));
                return Vec::new();
            }
        };
        let mut asks = Vec::new();
        for asked in stored {
            let stays = seed.status == STATUS_HARVESTED && !awaits_answer(&asked).await
                || asked.reply.is_some() && self.bot_of_session(&asked.session_id).await.is_some();
            if !stays {
                asks.push(asked);
            }
        }
        let ids: Vec<String> = asks.iter().map(|asked| asked.id.clone()).collect();
        if let Err(err) = self.store.close_asks(ids.clone(), ASK_CLOSED).await {
            self.logf(&format!("asks: closing the asks to {to}: {err}"));
            return Vec::new();
        }
        self.announce_closed_asks(&ids).await;
        let mut closed = Vec::new();
        for asked in asks.iter().filter(|asked| asked.reply.is_none()) {
            closed.push(SeedClosedAsk {
                id: asked.id.clone(),
                subject: asked.subject.clone(),
            });
            self.tell_asker_of_closed_seed(asked, seed, by).await;
        }
        closed
    }

    async fn tell_asker_of_closed_seed(&self, withdrawn: &Ask, seed: &Seed, by: Option<&Actor>) {
        let asker = &withdrawn.session_id;
        if by == Some(&self.party_of_session(asker).await.actor()) {
            return;
        }
        let Some(to) = self.work_mail_of(asker).await else {
            return;
        };
        let id = &withdrawn.id;
        let text = format!(
            "{} {} {}, which withdrew your ask {id} ({}) from the user, so no answer will come.",
            self.parties_now().await.actor(by).name,
            seed.status,
            seed.id,
            quote(&withdrawn.subject)
        );
        let item = Item {
            id: Uuid::new_v4().to_string(),
            to: to.clone(),
            kind: NOTICE.into(),
            source: WITHDRAWN_SOURCE.into(),
            key: id.clone(),
            text,
            hint: String::new(),
            notice: None,
        };
        if let Err(err) = self.store.put_inbox(item, self.clock.wall()).await {
            return self.logf(&format!(
                "asks: telling {asker} that {id} was withdrawn: {err}"
            ));
        }
        self.kick_inbox(&to);
    }
}
