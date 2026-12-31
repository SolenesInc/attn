use std::sync::Arc;

use attn_foundation::who::{Actor, Address, Party};
use attn_garden::garden::{Authorization, NOTE_KIND_AUTHORIZATION, Note, Seed};
use attn_garden::inbox::{AUTHORIZATION, Item};
use attn_protocol::go_values::REFUSAL_INVALID_INPUT;
use attn_protocol::{
    SeedAuthorization, SeedAuthorizationMessage, SeedAuthorizationResult, SeedAuthorizationUpdate,
    SessionID,
};
use attn_rt::golang;
use attn_rt::golang::quote;
use attn_store::InboxKey;
use attn_transcript::prompts::render_text;

use crate::prelude::*;
use attnd_base::garden::error::{Error, Result, refuse};
use attnd_base::garden::log::{LogEntry, SeedChange};
use attnd_base::garden::parties::Parties;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::garden::seeds::Stamp;

const ATTEMPTS: usize = 3;

fn party_at(address: &Address) -> Option<Party> {
    if let Some(session) = address.as_session() {
        return Some(Party::session(session));
    }
    address.as_member().cloned().map(Party::member)
}

/// What an authorization says now, and what telling the tender takes.
pub struct AuthorizationChange {
    seed: Seed,
    stamp: Stamp,
    changed: bool,
    caller_tends: bool,
    typed: Option<Item>,
    withdrawn: Option<InboxKey>,
}

/// Who changes an authorization, and to which words. No words clear it.
#[derive(Clone, Copy)]
struct AuthorizationAsked<'a> {
    seed: &'a str,
    text: &'a str,
    setter: Option<&'a Actor>,
    cause: &'a str,
    /// Whether the tender is told. Without it, nobody's standing is asked for.
    tell_tender: bool,
}

#[methods]
impl Daemon {
    /// Reads or sets the words of the user that a seed carries.
    pub async fn seed_authorization(
        self: &Arc<Self>,
        msg: &SeedAuthorizationMessage,
        by: Option<&Actor>,
    ) -> Result<SeedAuthorizationResult> {
        let text = msg.text.as_deref().unwrap_or_default().trim();
        let clear = msg.clear.unwrap_or_default();
        if !text.is_empty() && clear {
            return refuse(
                REFUSAL_INVALID_INPUT,
                format!(
                    "pass the new words or --clear, not both: {{attn seed authorization {} \"…\"}} | --clear",
                    msg.seed_id
                ),
            );
        }
        if text.is_empty() && !clear {
            let (seed, stamp) = self.read_seed(&msg.seed_id).await?;
            let seed = self.seed_wire(&seed, stamp).await;
            let authorization = seed.authorization.as_ref();
            return Ok(SeedAuthorizationResult {
                caller_tends: None,
                changed: false,
                update: authorization.and_then(|authorization| authorization.update.clone()),
                seed,
            });
        }
        let before_save = self.clock.now();
        let asked = AuthorizationAsked {
            seed: &msg.seed_id,
            text,
            setter: by,
            cause: msg
                .source_session_id
                .as_ref()
                .map_or("", SessionID::as_str)
                .trim(),
            tell_tender: true,
        };
        let change = self.write_authorization(asked).await?;
        if let Some(withdrawn) = &change.withdrawn {
            self.kick_inbox(&withdrawn.to);
        }
        let mut update = None;
        if let Some(item) = &change.typed {
            self.deliver_saved_inbox(&item.to, &item.id, before_save)
                .await;
            let parties = self.parties_now().await;
            update = self.authorization_update_view(&parties, &item.id).await;
        }
        let seed = self.seed_wire(&change.seed, change.stamp).await;
        if !change.changed
            && let Some(authorization) = &seed.authorization
        {
            update = authorization.update.clone();
        }
        Ok(SeedAuthorizationResult {
            caller_tends: change.caller_tends.then_some(true),
            changed: change.changed,
            seed,
            update,
        })
    }

    /// Saves words that the tender hears another way, such as in its first prompt.
    pub async fn save_seed_authorization(
        &self,
        seed: &str,
        text: &str,
        setter: Option<&Actor>,
        cause: &str,
    ) -> Result<()> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(());
        }
        let asked = AuthorizationAsked {
            seed,
            text,
            setter,
            cause,
            tell_tender: false,
        };
        self.write_authorization(asked).await.map(|_| ())
    }

    async fn write_authorization(
        &self,
        asked: AuthorizationAsked<'_>,
    ) -> Result<AuthorizationChange> {
        let AuthorizationAsked { text, setter, .. } = asked;
        for _ in 0..ATTEMPTS {
            let (seed, stamp) = self.read_seed(asked.seed).await?;
            let previous = seed.authorization.clone();
            let words = previous.as_ref().map_or("", |previous| &previous.text);
            let mut change = AuthorizationChange {
                seed: seed.clone(),
                stamp,
                changed: words != text,
                caller_tends: false,
                typed: None,
                withdrawn: None,
            };
            if !change.changed {
                return Ok(change);
            }
            let mut next = Authorization {
                text: text.into(),
                set_by: setter.cloned(),
                set_at: golang::rfc3339_nano(self.clock.wall()),
                ..Authorization::default()
            };
            let body = match text {
                "" => format!(
                    "Cleared the authorization. These words no longer apply: {}",
                    quote(words)
                ),
                text => text.into(),
            };
            if asked.tell_tender {
                self.check_seed_standing(&seed, setter, "set its authorization")
                    .await?;
                let parties = self.parties_now().await;
                let recorded = self.tender_of_record(&seed, &parties).await?;
                if let Some(tender) = seed.tender.clone().filter(|_| recorded.is_some()) {
                    let to = tender.clone().address();
                    if Some(&tender.actor()) == setter {
                        change.caller_tends = true;
                        change.withdrawn = Some(InboxKey {
                            to,
                            kind: AUTHORIZATION.into(),
                            key: seed.id.clone(),
                        });
                    } else {
                        let received = self.words_last_received(&to, previous.as_ref()).await;
                        let replaced = match (text, &received[..]) {
                            ("", "") => words,
                            (_, received) => received,
                        };
                        let update = self.update_text(&seed, &to, replaced, text, setter);
                        let item = Item {
                            id: uuid::Uuid::new_v4().to_string(),
                            text: update.await,
                            to,
                            kind: AUTHORIZATION.into(),
                            hint: String::new(),
                            source: seed.id.clone(),
                            key: seed.id.clone(),
                            notice: None,
                        };
                        next.typed_update = item.id.clone();
                        next.tender_last_received = received;
                        change.typed = Some(item);
                    }
                }
            }
            change.seed.authorization = Some(next);
            let cause = SessionID::new(asked.cause);
            let entry = LogEntry {
                note: Note {
                    seed: seed.id,
                    kind: NOTE_KIND_AUTHORIZATION.into(),
                    body,
                    author: setter.cloned(),
                    ..Note::default()
                },
                attention_requested: false,
                cause: cause.clone(),
            };
            let write = SeedChange {
                author: setter.cloned(),
                cause,
                entries: vec![entry],
                typed: change.typed.clone(),
                withdrawn: change.withdrawn.clone(),
                ..SeedChange::default()
            };
            let written = {
                let _roles = self.lock_garden_roles().await;
                self.write_seed_change(&change.seed, stamp.rev, &write)
                    .await
            };
            match written {
                Ok(written) => {
                    change.stamp = written.stamp;
                    return Ok(change);
                }
                Err(err) if err.is_conflict() => {}
                Err(err) => return Err(err),
            }
        }
        Err(Error::Other(format!(
            "{} was rewritten under all {ATTEMPTS} attempts to save its authorization; try again",
            asked.seed
        )))
    }

    /// The words that a tender knows. It does not know those of an update that it has not read.
    async fn words_last_received(
        &self,
        tender: &Address,
        current: Option<&Authorization>,
    ) -> String {
        let Some(current) = current else {
            return String::new();
        };
        if !current.typed_update.is_empty()
            && let Ok(Some(item)) = self.store.inbox_item(&current.typed_update).await
            && item.read_at.is_empty()
            && item.item.to == *tender
        {
            return current.tender_last_received.clone();
        }
        current.text.clone()
    }

    /// The empty string when nobody the garden knows set it.
    pub async fn authorization_setter_name(&self, setter: Option<&Actor>) -> String {
        match setter.is_some_and(Actor::has_own_name) {
            true => self.parties_now().await.actor(setter).name,
            false => String::new(),
        }
    }

    async fn update_text(
        &self,
        seed: &Seed,
        tender: &Address,
        replaced: &str,
        text: &str,
        setter: Option<&Actor>,
    ) -> String {
        let set_by = self.authorization_setter_name(setter).await;
        let tools = self.address_carries_agent_tools(tender).await.to_string();
        let mut values = vec![
            ("seed_id", &seed.id[..]),
            ("seed_title", &seed.title),
            ("previous", replaced),
            ("set_by", &set_by),
            ("agent_tools", &tools),
        ];
        if text.is_empty() {
            return render_text("delegation", "authorization-cleared", &values);
        }
        values.push(("authorization", text));
        render_text("delegation", "authorization-update", &values)
    }

    pub async fn seed_authorization_view(
        &self,
        parties: &Parties,
        authorization: Option<&Authorization>,
    ) -> Option<SeedAuthorization> {
        let authorization = authorization?;
        let update = self.authorization_update_view(parties, &authorization.typed_update);
        Some(SeedAuthorization {
            set_at: authorization.set_at.clone(),
            set_by: parties.actor(authorization.set_by.as_ref()),
            text: authorization.text.clone(),
            update: update.await,
        })
    }

    /// Takes back the words that agents who no longer tend their seed have not read.
    pub async fn withdraw_former_tenders_authorizations(&self) -> Result<()> {
        for update in self.store.unread_authorizations().await? {
            let (seed, _) = self.read_seed(&update.key).await?;
            let tends = seed
                .tender
                .is_some_and(|tender| tender.address() == update.to);
            if !tends {
                self.withdraw_from_inbox(&update.to, &update.kind, &update.key)
                    .await?;
            }
        }
        Ok(())
    }

    /// Whether the tender was told the words, as the item in its mailbox says.
    pub async fn authorization_update_view(
        &self,
        parties: &Parties,
        item_id: &str,
    ) -> Option<SeedAuthorizationUpdate> {
        if item_id.is_empty() {
            return None;
        }
        let item = self.store.inbox_item(item_id).await.ok()??;
        let mut view = SeedAuthorizationUpdate {
            needs_approval: None,
            recipient: parties.view(&party_at(&item.item.to)?),
            typed_at: None,
        };
        if !item.read_at.is_empty() {
            if !item.read_by.is_empty() {
                view.recipient.session_id = Some(SessionID::new(&item.read_by));
            }
            view.typed_at = Some(item.read_at);
            return Some(view);
        }
        if let Some(holder) = self.inbox_holder(&item.item.to).await {
            view.needs_approval =
                (holder.state == attn_protocol::SessionState::PendingApproval).then_some(true);
            view.recipient.session_id = Some(holder.id);
        }
        Some(view)
    }
}
