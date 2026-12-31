//! An ask as the clients see it, and who gets its answer.

use std::io;
use std::time::UNIX_EPOCH;

use attn_asks::ask;
use attn_foundation::command::CommandError;
use attn_foundation::who::Address;
use attn_protocol::{AskPart, AskReply, AttachmentOwner};
use attn_rt::files;
use attn_rt::golang::{parse_rfc3339, quote, rfc3339_nano};
use attn_store::Ask;

use crate::prelude::*;
use attnd_base::asks::reading::{ShownAsk, some_text};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

/// Whether the ask has a question. One that does not read counts as one that has.
pub async fn awaits_answer(asked: &Ask) -> bool {
    let markdown = asked.markdown.clone();
    files::run(move |_| {
        let parts = ask::read(&markdown, UNIX_EPOCH);
        parts.map_or(true, |parts| ask::awaits_answer(&parts))
    })
    .await
}

#[methods]
impl Daemon {
    pub async fn read_ask(&self, stored: Ask) -> Result<ShownAsk, CommandError> {
        let to_user_at = match &stored.passed_at[..] {
            "" => &stored.created_at,
            passed_at => passed_at,
        };
        let opened_at = parse_rfc3339(to_user_at).ok_or_else(|| {
            let at = quote(to_user_at);
            CommandError::internal(
                "read ask",
                io::Error::other(format!(
                    "ask {} opened at {at}, which is no time",
                    stored.id
                )),
            )
        })?;
        let markdown = stored.markdown.clone();
        let parts = files::run(move |_| ask::read(&markdown, opened_at))
            .await
            .map_err(|err| CommandError::internal("read ask", io::Error::other(err)))?;
        self.describe_ask(stored, parts).await
    }

    pub async fn describe_ask(
        &self,
        stored: Ask,
        mut parts: Vec<AskPart>,
    ) -> Result<ShownAsk, CommandError> {
        let mut references = self.wire_references(&stored.references);
        for amendment in &stored.amendments {
            parts.push(AskPart {
                markdown: Some(amendment.markdown.clone()),
                amended_at: Some(rfc3339_nano(amendment.amended_at)),
                ..AskPart::default()
            });
            references.extend(self.wire_references(&amendment.references));
        }
        let mut wire = attn_protocol::Ask {
            id: stored.id.clone(),
            session_id: stored.session_id.clone(),
            subject: stored.subject.clone(),
            parts,
            base_dir: stored.base_dir.clone(),
            host: self.store.wire_host(&stored.host),
            cwd: (!stored.cwd.is_empty()).then(|| stored.cwd.clone()),
            references: Some(references).filter(|references| !references.is_empty()),
            created_at: stored.created_at.clone(),
            re: stored.re.clone(),
            reply: stored.reply.clone(),
            ..attn_protocol::Ask::default()
        };
        wire = self.with_ask_commands(wire).await;
        let stranded = self.why_stranded(&stored, "").await;
        wire.stranded = stranded.map(|_| true);
        let profile = if let Some(seed) = stored.to.as_tender_of() {
            let (seed, _) = self.read_seed(seed).await?;
            wire.seed_id = Some(seed.id);
            wire.seed_title = Some(seed.title);
            wire.seed_slug = some_text(&seed.step_slug);
            seed.profile_id
        } else if let Some(member) = stored.to.as_member() {
            wire.crew_member = Some(member.to_string());
            self.crew_profile_id(member).await
        } else {
            let asker = self
                .store
                .across_profiles("resolves the asking session's profile for an ask")
                .session(stored.session_id.as_str())
                .await;
            asker
                .map(|asker| asker.profile_id)
                .unwrap_or_default()
                .into_inner()
        };
        if let Some(reply) = &stored.reply {
            let owner = AttachmentOwner {
                kind: attn_protocol::AttachmentOwnerKind::Ask,
                id: stored.id.clone(),
            };
            let files = self
                .store
                .owned_attachments(&profile, &owner)
                .await
                .map_err(|err| CommandError::internal("read ask attachments", err))?;
            if !files.is_empty() {
                wire.reply = Some(AskReply {
                    attachments: Some(files),
                    ..reply.clone()
                });
            }
        }
        Ok(ShownAsk {
            stored,
            wire,
            profile,
        })
    }

    /// Whom the answer goes to: the one asked for, or the asker of an ask without questions about a seed nobody tends.
    pub async fn reply_address(&self, asked: &Ask) -> Address {
        let Some(seed) = asked.to.as_tender_of() else {
            return asked.to.clone();
        };
        if awaits_answer(asked).await {
            return asked.to.clone();
        }
        match self.read_seed(seed).await {
            Ok((seed, _)) if seed.tender.is_none() => {}
            _ => return asked.to.clone(),
        }
        let asker = self.inbox_address_of(asked.session_id.as_str()).await;
        match self.inbox_holder(&asker).await {
            Some(_) => asker,
            None => asked.to.clone(),
        }
    }

    /// Why no agent would take the answer, or None when one would. The session `closing` counts as closed.
    pub async fn why_stranded(&self, asked: &Ask, closing: &str) -> Option<String> {
        let to = self.reply_address(asked).await;
        if to.as_member().is_some() {
            return None;
        }
        if let Some(session) = to.as_session() {
            let closed = session == closing
                || self
                    .store
                    .across_profiles("checks whether the ask's target session is still open")
                    .session(session)
                    .await
                    .is_none();
            return closed.then(|| "the session that asked has closed".into());
        }
        let seed = to.as_tender_of().unwrap_or_default();
        self.why_no_tender_reads(seed, closing).await
    }

    /// Why nobody would read the mail of a seed's tender, or None when somebody would. The session `closing` counts as closed.
    pub async fn why_no_tender_reads(&self, id: &str, closing: &str) -> Option<String> {
        match self.inbox_recipient(&Address::tender_of(id)).await {
            Err(err) => return Some(format!("attn cannot tell who tends {id}: {err}")),
            Ok(of) if of.member.is_some() => return None,
            Ok(of)
                if of
                    .holder
                    .as_ref()
                    .is_some_and(|holder| holder.id.as_str() != closing) =>
            {
                return None;
            }
            Ok(_) => {}
        }
        let seed = match self.read_seed(id).await {
            Ok((seed, _)) => seed,
            Err(err) => return Some(format!("attn cannot read {id}: {err}")),
        };
        let wait = match self.open_wait_of(&seed).await {
            Ok(Some(wait)) => wait,
            Ok(None) if seed.tender.is_none() => return Some(format!("nobody tends {id}")),
            Ok(None) => {
                return Some(format!(
                    "the session tending {id} has closed, and the seed has no open wait"
                ));
            }
            Err(err) => return Some(format!("attn cannot read the wait of {id}: {err}")),
        };
        if !self.tender_resume_on(&seed.profile_id).await {
            return Some(format!(
                "{id} waits, but garden.tender_resume=off resumes no closed tender"
            ));
        }
        let blocked = self.tender_resume_blocked_by(&seed.id, &wait);
        some_text(&blocked)
            .map(|why| format!("{id} waits, but attn cannot resume its tender: {why}"))
    }
}
