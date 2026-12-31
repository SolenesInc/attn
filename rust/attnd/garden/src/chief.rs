//! Handing a seed to the profile's Chief, who decides where its work goes on.

use std::sync::Arc;

use attn_foundation::command::{Caller, SeedSendToChiefArgs, Then};
use attn_foundation::who::{Actor, Address};
use attn_garden::garden::{
    Ask, Claim, Note, Outcome, Standing, Verb, closed, transition, validate_note,
};
use attn_garden::inbox::{Item, NOTICE};
use attn_protocol::go_values::{
    MAX_NOTE_BYTES, NOTE_KIND_NOTE, REFUSAL_CONFLICT, REFUSAL_LIMIT, REFUSAL_WRONG_STATE,
};
use attn_protocol::{
    AgentMsgStatus, ProfileRef, SeedContinuation, SeedSendToChiefMessage, SeedSendToChiefResult,
    SessionID,
};
use attn_rt::{CancelCtx, golang};
use attn_transcript::prompts::render_text;

use crate::commands::Answer;
use crate::error::failure;
use crate::prelude::*;
use attnd_base::garden::commands::some_text;
use attnd_base::garden::error::{Result, refuse};
use attnd_base::garden::log::{LogEntry, SeedCause, SeedChange, SeedEvent, lifecycle_occurrence};
use attnd_base::garden::scope::Scope;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const MAX_GUIDANCE_BYTES: usize = MAX_NOTE_BYTES as usize / 2;

fn assignment_note(continuation: Option<&SeedContinuation>, guidance: &str) -> String {
    let mut body = String::from("Sent to Chief to decide the next working context.");
    if let Some(saved) = continuation {
        let named = [
            (
                "\n\nSaved folder: ",
                Some(saved.cwd.as_unverified_str()),
                "`",
            ),
            (
                "\nSaved repository: ",
                saved
                    .repository_root
                    .as_ref()
                    .map(|r| r.as_unverified_str()),
                "`",
            ),
            ("\nSaved branch: ", saved.branch.as_deref(), "`"),
            (
                "\nAutomatic Handover: ",
                saved.placement_reason.as_deref(),
                "",
            ),
        ];
        for (label, value, mark) in named {
            let value = value.map(str::trim).unwrap_or_default();
            if !value.is_empty() {
                body += &format!("{label}{mark}{value}{mark}");
            }
        }
    }
    if !guidance.is_empty() {
        body += &format!("\n\nUser guidance:\n{guidance}");
    }
    body
}

#[methods]
impl Daemon {
    pub async fn send_seed_to_chief(
        self: &Arc<Self>,
        m: &SeedSendToChiefMessage,
        profile: &str,
        by: Option<&Actor>,
    ) -> Result<SeedSendToChiefResult> {
        let Some(chief) = self.chief_party(profile).await else {
            return refuse(
                REFUSAL_WRONG_STATE,
                "this profile has no Chief yet; attn creates it at the next daemon start",
            );
        };
        let chief_session = self.live_session_of(&chief).await.unwrap_or_default();
        let guidance = m.guidance.as_deref().unwrap_or_default().trim();
        if guidance.len() > MAX_GUIDANCE_BYTES {
            return refuse(
                REFUSAL_LIMIT,
                format!(
                    "chief guidance is {} bytes and the limit is {MAX_GUIDANCE_BYTES}",
                    guidance.len()
                ),
            );
        }
        let (seed, stamp) = self.read_seed(&m.seed_id).await?;
        let id = &seed.id;
        if closed(&seed.status) {
            return refuse(
                REFUSAL_WRONG_STATE,
                format!(
                    "{id} is {}; replant it before sending it to Chief",
                    seed.status
                ),
            );
        }
        if m.expected_rev <= 0 || stamp.rev != m.expected_rev {
            return refuse(
                REFUSAL_CONFLICT,
                format!("{id} changed since you opened it; refresh it before sending it to Chief"),
            );
        }
        let mut unclaimed = seed.clone();
        unclaimed.tender = None;
        let tend = Ask {
            actor: Some(chief.clone().actor()),
            claimant: Some(chief.clone()),
            ..Ask::default()
        };
        let nobody = Standing {
            claim: Claim::Lapsed,
            oversees: false,
            tender_name: String::new(),
        };
        let mut next = match transition(&unclaimed, Verb::Tend, &tend, &nobody, &[])? {
            Outcome::Moved { seed, .. } => *seed,
            Outcome::Unchanged => unclaimed,
        };
        if next.status != seed.status {
            next.state_changed_at = golang::rfc3339_nano(self.clock.wall());
        }
        let continuation = self.seed_continuation(&seed).await;
        let body = assignment_note(continuation.as_ref(), guidance);
        validate_note(&body)?;
        let cause = m
            .source_session_id
            .as_ref()
            .map_or("", SessionID::as_str)
            .trim();
        let tended = SeedCause {
            session: SessionID::new(cause),
            by,
            notified_session: chief_session.clone(),
            directly_notified: Some(chief),
        };
        let change = SeedChange {
            author: by.cloned(),
            cause: SessionID::new(cause),
            events: vec![SeedEvent {
                occurrence: lifecycle_occurrence(Verb::Tend, id, true, tended)?,
                detail: "sent to the chief".into(),
            }],
            entries: vec![LogEntry {
                note: Note {
                    seed: id.clone(),
                    kind: NOTE_KIND_NOTE.into(),
                    body,
                    author: by.cloned(),
                    ..Note::default()
                },
                attention_requested: false,
                cause: Default::default(),
            }],
            ..SeedChange::default()
        };
        let roles = self.lock_garden_roles().await;
        let mut written = self.write_seed_change(&next, stamp.rev, &change).await;
        if written.is_ok()
            && let Err(err) = self.discard_all_ineligible_bells(&roles).await
        {
            written = Err(err);
        }
        drop(roles);
        let written = match written {
            Err(err) if err.is_conflict() => {
                return refuse(
                    REFUSAL_CONFLICT,
                    format!("{id} changed while it was being sent to Chief; refresh the garden"),
                );
            }
            written => written?,
        };
        let (status, detail) = self.deliver_assignment(&chief_session, id).await;
        let mut wire = self.seed_wire(&next, written.stamp).await;
        wire.continuation = self.seed_continuation(&next).await;
        Ok(SeedSendToChiefResult {
            chief_session_id: chief_session,
            delivery_status: status,
            detail,
            seed: wire,
        })
    }

    async fn deliver_assignment(&self, chief: &SessionID, seed: &str) -> (AgentMsgStatus, String) {
        let item = Item {
            id: String::new(),
            to: Address::tender_of(seed),
            kind: NOTICE.into(),
            text: render_text("chief", "seed-assignment", &[("seed_id", seed)]),
            hint: String::new(),
            source: String::new(),
            key: String::new(),
            notice: None,
        };
        match self.send_to_inbox(item).await {
            Err(err) => {
                self.logf(&format!(
                    "seed send to Chief: queue {seed} for {chief}: {err}"
                ));
                (
                    AgentMsgStatus::Refused,
                    "Chief now tends the seed, but its inbox item could not be recorded; the assignment remains on the seed log".into(),
                )
            }
            Ok(receipt) if !receipt.rang => (AgentMsgStatus::Queued, receipt.detail),
            Ok(_) => (AgentMsgStatus::Notified, "notified Chief".into()),
        }
    }

    pub async fn seed_send_to_chief_command(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: SeedSendToChiefArgs,
    ) -> Answer {
        let shown = self.show_for(&ctx, &caller, args.seed.trim(), None).await?;
        let asked = Scope {
            seed: shown.seed.id.clone(),
            ..Scope::default()
        };
        let scope = self.command_scope(&caller, asked).await?;
        let msg = SeedSendToChiefMessage {
            seed_id: scope.seed,
            expected_rev: shown.seed.rev,
            guidance: some_text(args.guidance.trim()),
            source_session_id: some_text(&scope.session).map(SessionID::new),
            profile_id: Some(ProfileRef::new(scope.profile.as_str())),
            ..SeedSendToChiefMessage::default()
        };
        let by = self.caller_actor(&caller).await;
        let sent = self
            .send_seed_to_chief(&msg, scope.profile.as_str(), by.as_ref())
            .await;
        Then::answer(&sent.map_err(failure("send-to-chief"))?)
    }
}
