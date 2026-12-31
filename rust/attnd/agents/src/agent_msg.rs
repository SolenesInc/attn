//! The messages that agents send each other.

use std::sync::Arc;
use std::time::Duration;

use attn_foundation::command::{
    AgentMsgArgs, CODE_CROSS_PROFILE, CODE_SEED_NOT_FOUND, CODE_SESSION_NOT_FOUND, Caller,
    HandlerError, Refusal, Then, refuse,
};
use attn_foundation::protocol::RefusedError;
use attn_foundation::sessionref;
use attn_foundation::who::{Actor, Address, Party};
use attn_garden::garden::validate_id;
use attn_garden::inbox::{Message, PEER_MESSAGE, PeerGuardCounts, Receipt, users_voice};
use attn_protocol::go_values::REFUSAL_WRONG_STATE;
use attn_protocol::{AgentMsgResult, AgentMsgStatus, ProfileID, Session, SessionID};
use attn_rt::golang::{duration_string, quote, rfc3339_nano};
use attn_rt::{CancelCtx, golang, pausepoint};
use attn_session_monitor::{InputError, prompt_ready};
use uuid::Uuid;

use crate::prelude::*;
use attnd_base::agents::agent_msg::{
    DEDUPE_WINDOW, RATE_WINDOW, content_refusal, pace_refusal, reads_inbox_doorbells,
};
use attnd_base::pausepoints;
use attnd_base::sessions::session_resolve::NotOneSession;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const QUEUE_CAP: usize = 50;

pub const NOT_TAKING_INPUT: &str = "queued (target is not taking input right now — lands when it is running again; don't wait for a reply)";

pub const RING_OUTSTANDING: &str =
    "queued (target already has an inbox doorbell; this message is in the same unread batch)";

pub const NO_PROMPT_READER: &str = "queued (target is a shell pane, so attn will not type at it; the message waits for `attn agent inbox` there)";

pub const TURN_LAPSED_SUFFIX: &str = "; the message waits for the turn to end)";

pub fn register(f: &mut Features) {
    f.catalog_legacy("agent msg", Daemon::run_agent_msg);
}

fn guard_verdict(counts: &PeerGuardCounts) -> Option<String> {
    let (is_repeated, sent) = (counts.duplicate_from_sender, counts.from_sender_in_window);
    if let Some(refusal) = pace_refusal("session", is_repeated, sent) {
        return Some(refusal);
    }
    if counts.unread_for_recipient >= QUEUE_CAP {
        return Some(format!(
            "that session has {} unread messages and the queue cap is {QUEUE_CAP}; it has to read some before more arrive",
            counts.unread_for_recipient
        ));
    }
    None
}

pub fn session_display_name(session: &Session) -> String {
    let title = session.title.as_deref().unwrap_or_default();
    match (session.label.trim(), title) {
        ("", "") => sessionref::short(session.id.as_str()).into_owned(),
        ("", title) => title.into(),
        (label, _) => label.into(),
    }
}

/// Why attn's input did not go in, for the one who sent it.
pub fn queued_detail(refusal: Option<&InputError>) -> String {
    match refusal {
        Some(InputError::BlockedByApproval) => {
            "queued (target is waiting on an approval — lands when the approval clears)".into()
        }
        Some(InputError::UserTyping(_)) => {
            "queued (the user typed in the target moments ago; lands once they have stopped typing for a while)".into()
        }
        Some(InputError::SessionStopped(Some(after))) => format!(
            "queued (the user stopped the target; lands after the user's next prompt there, or in {} at most)",
            duration_string(golang::round(*after, Duration::from_secs(1)))
        ),
        Some(InputError::SessionStopped(None)) => {
            "queued (the user stopped the target; lands after the user's next prompt there)".into()
        }
        Some(InputError::SessionClosing) => {
            "queued (target is compacting before it closes; lands once it has closed, and wakes it again if its seed waits)".into()
        }
        _ => NOT_TAKING_INPUT.into(),
    }
}

fn sender_refusal(sender: &str) -> Refusal {
    refuse(
        CODE_SESSION_NOT_FOUND,
        format!(
            "the sender {} is not a session on this daemon",
            quote(sender)
        ),
    )
}

fn refused(detail: impl Into<String>) -> AgentMsgResult {
    AgentMsgResult {
        status: AgentMsgStatus::Refused,
        detail: detail.into(),
        ..AgentMsgResult::default()
    }
}

/// Who sends a message, and the profile that its recipient is looked for in.
pub struct Sender {
    actor: Actor,
    profile: String,
    /// None for a client.
    session: Option<SessionID>,
}

#[methods]
impl Daemon {
    /// The session that a command runs for, of the caller's own profile.
    pub async fn session_of_caller(&self, caller: &Caller) -> Option<Session> {
        let scope = match caller.profile.is_empty() {
            true => self.store.session_profile_id(&caller.session).await,
            false => Ok(ProfileID::new(caller.profile.as_str())),
        };
        let scope = scope.unwrap_or_default();
        let session = self
            .store
            .across_profiles("the next line drops a session of another profile")
            .session(&caller.session)
            .await;
        session.filter(|session| session.profile_id == scope)
    }

    async fn run_agent_msg(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: AgentMsgArgs,
    ) -> Result<Then, HandlerError> {
        let sender = self.message_sender(&caller).await?;
        if args.steer && args.interrupt {
            let refusal = "--steer goes into the running turn and --interrupt stops it; pass one";
            return Err(refuse("steer_and_interrupt", refusal).into());
        }
        if args.steer && args.as_user {
            let refusal =
                "a steer reaches the recipient as a note from attn, never as the user's words";
            return Err(refuse("as_user_with_steer", refusal).into());
        }
        let content = args.text.trim();
        if let Some(detail) = content_refusal(content) {
            return Then::answer(&refused(detail));
        }
        let target = args.target.trim();
        let mut address = self
            .message_address(&caller, &sender.profile, target)
            .await?;
        if let Some(holder) = self.inbox_holder(&address).await
            && self.outlast_session_close(holder.id.as_str()).await
        {
            address = self
                .message_address(&caller, &sender.profile, target)
                .await?;
        }
        if let Some(member) = address.as_member()
            && let Ok(retired) = self.crew_member(member.as_str()).await
            && retired.retired
        {
            return Then::answer(&refused(format!("{} is retired", retired.name)));
        }
        if let Some(lost) = self.lost_worker(&address).await {
            return Then::answer(&refused(lost));
        }
        let mut result = AgentMsgResult::default();
        if let Some(target) = self.inbox_holder(&address).await {
            result.target_session_id = target.id.clone();
            if let Some(writer) = &sender.session {
                self.refuse_message_between_bots(writer.as_str(), target.id.as_str())
                    .await?;
            }
            if sender.session.as_ref() == Some(&target.id) {
                return Then::answer(&AgentMsgResult {
                    target_session_id: target.id,
                    ..refused("that is this session; a message to yourself is not a conversation")
                });
            }
            if args.as_user && !reads_inbox_doorbells(&target) {
                let refusal = format!(
                    "{} is a shell pane: no agent there takes the user's words, and `{{attn agent inbox}}` never shows them",
                    session_display_name(&target)
                );
                return Err(refuse("as_user_to_shell_pane", refusal).into());
            }
        }
        let now = self.clock.wall();
        let counts = self
            .store
            .peer_message_guard_counts(
                &sender.actor,
                &address,
                content,
                now - DEDUPE_WINDOW,
                now - RATE_WINDOW,
            )
            .await
            .inspect_err(|err| self.logf(&format!("agent msg guard counts: {err}")))?;
        if let Some(verdict) = guard_verdict(&counts) {
            return Then::answer(&AgentMsgResult {
                target_session_id: result.target_session_id,
                ..refused(verdict)
            });
        }
        let turn = match (args.steer, args.interrupt) {
            (true, _) => attn_protocol::PeerTurn::Steer,
            (_, true) => attn_protocol::PeerTurn::Interrupt,
            _ => attn_protocol::PeerTurn::default(),
        };
        let message = Message {
            id: Uuid::new_v4().to_string(),
            sender: Some(sender.actor),
            body: content.into(),
            created_at: rfc3339_nano(now),
            turn,
            as_user: args.as_user,
        };
        let before_save = self.clock.now();
        let saved = self.store.put_peer_message(message.clone(), &address).await;
        let failed = saved.as_ref().err().map(ToString::to_string);
        pausepoint::done(pausepoints::PEER_MESSAGE_SAVED, failed.as_deref()).await;
        saved?;
        let receipt = self
            .deliver_saved_inbox(&address, &message.id, before_save)
            .await;
        self.describe_delivery(&mut result, &address, &message, receipt)
            .await;
        Then::answer(&result)
    }

    /// The user reads what bots write to each other in both chats, which only `bot_msg` shows there.
    async fn refuse_message_between_bots(
        &self,
        writer: &str,
        target: &str,
    ) -> Result<(), HandlerError> {
        let Some(writer) = self.bot_running(writer).await else {
            return Ok(());
        };
        let Some(reader) = self.bot_running(target).await else {
            return Ok(());
        };
        if writer.id == reader.id {
            return Ok(());
        }
        let refusal = format!(
            "{} is a bot. A bot writes to another bot with bot_msg, so that the user sees it in both chats.",
            reader.name
        );
        Err(RefusedError::new(REFUSAL_WRONG_STATE, refusal).into())
    }

    async fn message_sender(&self, caller: &Caller) -> Result<Sender, HandlerError> {
        if let Some(client) = &caller.client {
            return Ok(Sender {
                actor: Actor::client(&client.id[..]),
                profile: caller.profile.clone(),
                session: None,
            });
        }
        if caller.session.is_empty() {
            let refusal = "no sender: this shell is not an attn session, so pass --source-session <id> (`{attn agent list}` names the sessions)";
            return Err(refuse("no_sender", refusal).into());
        }
        let Some(session) = self.session_of_caller(caller).await else {
            return Err(sender_refusal(&caller.session).into());
        };
        Ok(Sender {
            actor: self.party_of_session(session.id.as_str()).await.actor(),
            profile: session.profile_id.into_inner(),
            session: Some(session.id),
        })
    }

    async fn describe_delivery(
        self: &Arc<Self>,
        result: &mut AgentMsgResult,
        address: &Address,
        message: &Message,
        receipt: Receipt,
    ) {
        result.status = if receipt.rang {
            AgentMsgStatus::Notified
        } else {
            AgentMsgStatus::Queued
        };
        result.detail = receipt.detail.clone();
        let holder = self.inbox_holder(address).await;
        if let Some(holder) = &holder {
            result.target_session_id = holder.id.clone();
        }
        if let Some(member) = address.as_member().filter(|_| receipt.rang) {
            let member = Party::member(member.clone());
            result.detail = format!("notified {}", self.party_name(&member).await);
        }
        if let Some(holder) = holder.as_ref().filter(|_| receipt.rang) {
            result.detail += self.overtime_note(holder.id.as_str()).await;
        }
        result.as_user = message.as_user.then_some(true);
        if let Some(holder) = holder.filter(|_| !message.turn.is_empty())
            && let Some((status, detail)) = self.peer_turn_result(message, &receipt, &holder).await
        {
            result.status = status;
            result.detail = detail;
        }
        result.message_id = receipt.item_id;
    }

    async fn message_address(
        &self,
        caller: &Caller,
        profile: &str,
        target: &str,
    ) -> Result<Address, HandlerError> {
        if validate_id(target).is_ok() {
            let required = self.require_seed_in_profile(target, profile, false).await;
            let required = required.map_err(|err| match caller.client {
                Some(_) => err.hiding_other_profiles(),
                None => err,
            });
            required.map_err(|err| refuse(CODE_CROSS_PROFILE, err.to_string()))?;
            let seed = self.read_seed(target).await;
            let (seed, _) = seed.map_err(|err| refuse(CODE_SEED_NOT_FOUND, err.to_string()))?;
            let worker = self.worker_on(&seed, &caller.session).await;
            return Ok(worker.unwrap_or_else(|| Address::tender_of(seed.id)));
        }
        let member = self.crew_member_in(profile, target).await;
        let unread = match member {
            Ok(Some(member)) => match member.key {
                Some(key) => return Ok(super::inbox::member_address(key)),
                None => None,
            },
            Ok(None) => None,
            Err(err) => Some(err),
        };
        let found = self.resolve_live_target_session(target, profile).await;
        if let Err(NotOneSession::NotFound) = found
            && let Some(worker) = self.worker_named(target, profile, &caller.session).await
        {
            return Ok(worker);
        }
        let refusal = match (found, unread) {
            (Ok(found), _) if found.profile == profile => {
                return Ok(self.inbox_address_of(&found.id).await);
            }
            (Err(_), Some(unread)) => return Err(unread),
            (Ok(_) | Err(NotOneSession::NotFound), _) => refuse(
                "session_or_crew_member_not_found",
                format!(
                    "no session or crew member matches {}; `{{attn agent list}}` names sessions and `{{attn crew list}}` names members",
                    quote(target)
                ),
            ),
            (Err(NotOneSession::SeveralNamed(named)), None) => refuse(
                "ambiguous_session",
                attnd_base::sessions::session_resolve::several_named(target, &named),
            ),
            (Err(_), None) => refuse(
                "ambiguous_session",
                format!(
                    "{} matches more than one session; give more of the full id (`{{attn agent list --json}}` carries full ids)",
                    quote(target)
                ),
            ),
        };
        Err(refusal.into())
    }

    /// What became of a message that was meant for the running turn. None when nothing is known beyond the receipt.
    async fn peer_turn_result(
        &self,
        message: &Message,
        receipt: &Receipt,
        holder: &Session,
    ) -> Option<(AgentMsgStatus, String)> {
        let record = self.store.peer_message_record(&message.id).await.ok()?;
        let as_user = users_voice(PEER_MESSAGE, Some(message));
        let holder = session_display_name(holder);
        if !record.delivered_as.is_empty() {
            return Some(took_mid_turn(&record.delivered_as, &holder, as_user));
        }
        if !record.message.turn.is_empty() {
            let turn = &record.message.turn;
            return record.held.then(|| took_mid_turn(turn, &holder, as_user));
        }
        if !record.turn_lapse.is_empty() {
            return Some((AgentMsgStatus::Queued, record.turn_lapse));
        }
        (!receipt.rang).then(|| {
            let detail = format!(
                "queued (the recipient could not take the {} mid-turn{TURN_LAPSED_SUFFIX}",
                message.turn
            );
            (AgentMsgStatus::Queued, detail)
        })
    }

    async fn overtime_note(self: &Arc<Self>, recipient: &str) -> &'static str {
        let view = self.session_runtime_view(recipient).await;
        let in_overtime = view.is_some_and(|view| {
            view.overtime.began()
                && !prompt_ready(&view.record.core.state, &view.record.core.state_reason)
        });
        match in_overtime {
            true => "; it takes the message at its next step, because its run is in overtime",
            false => "",
        }
    }
}

fn took_mid_turn(
    turn: &attn_protocol::PeerTurn,
    recipient: &str,
    as_user: bool,
) -> (AgentMsgStatus, String) {
    if *turn == attn_protocol::PeerTurn::Steer {
        return (
            AgentMsgStatus::Steered,
            format!("{recipient} gets your message at its next step; its turn goes on"),
        );
    }
    let starts = match as_user {
        true => "your text starts its next turn as the user's words",
        false => "your message starts its next turn",
    };
    (
        AgentMsgStatus::Interrupted,
        format!("{recipient}'s turn stopped; {starts}"),
    )
}
