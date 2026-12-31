//! What an agent reads from its inbox, and the words that its mail is shown in.

use std::sync::Arc;

use attn_foundation::command::{
    AgentInboxArgs, AgentMsgStatusArgs, Caller, HandlerError, Refusal, Then, refuse, usage,
};
use attn_foundation::setting::PHONE_ACCESS_ENABLED;
use attn_foundation::who::{Actor, Address};
use attn_garden::inbox::{
    DEFAULT_INBOX_LIMIT, MAX_INBOX_LIMIT, Message, NOTICE, PEER_MESSAGE, PeerRecord, QUICK_CAPTURE,
    SEED_UPDATE, State, quick_capture_text,
};
use attn_protocol::{
    ActorView, AgentInboxBatchResult, AgentInboxItem, AgentMessageState, AgentPeerMessage, Session,
    SessionID,
};
use attn_rt::golang::quote;
use attn_rt::{BoxFuture, CancelCtx};
use attn_store::{InboxDelivery, Kind, StoreError, quick_capture_inbox_id};
use attn_transcript::prompts::render_text;

use crate::prelude::*;
use attnd_base::asks::quick_captures::quick_capture_read;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const CODE_NOT_FOUND: &str = "message_not_found";

pub fn register(f: &mut Features) {
    f.catalog_legacy("agent inbox", Daemon::run_agent_inbox);
    f.catalog_legacy("agent msg-status", Daemon::run_agent_msg_status);
}

pub struct InboxRead {
    result: AgentInboxBatchResult,
    after: Option<BoxFuture<()>>,
    marked_read: bool,
}

fn not_found(message: &str, whose: &str) -> Refusal {
    let text = format!("message {} was not found for this {whose}", quote(message));
    refuse(CODE_NOT_FOUND, text)
}

#[methods]
impl Daemon {
    async fn run_agent_inbox(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: AgentInboxArgs,
    ) -> Result<Then, HandlerError> {
        let message = args.message.trim();
        if args.limit.is_some() && !message.is_empty() {
            return Err(usage("{limit} cannot be used with a message id").into());
        }
        let limit = args.limit.unwrap_or(DEFAULT_INBOX_LIMIT);
        if !(1..=MAX_INBOX_LIMIT).contains(&limit) {
            let refusal = format!("{{limit}} must be between 1 and {MAX_INBOX_LIMIT}");
            return Err(usage(refusal).into());
        }
        let recipient = self.mailbox_session(&caller).await?;
        let mut read = match message.is_empty() {
            true => self.agent_inbox_batch(&recipient.id, limit).await?,
            false => self.agent_inbox_entry(&recipient, message).await?,
        };
        if read.marked_read {
            self.recheck_workers_read_by(recipient.id.as_str());
        }
        if args.render {
            read.result.text = Some(inbox_text(&read.result));
        }
        Ok(Then {
            after: read.after,
            shown_once: read.marked_read,
            ..Then::answer::<HandlerError>(&read.result)?
        })
    }

    async fn mailbox_session(&self, caller: &Caller) -> Result<Session, Refusal> {
        if caller.session.is_empty() {
            let refusal =
                "no session identity: run this inside an attn session or pass {session} <id>";
            return Err(refuse("no_session", refusal));
        }
        let session = self.session_of_caller(caller).await;
        session.ok_or_else(|| {
            let refusal = format!(
                "the session {} is not on this daemon",
                quote(&caller.session)
            );
            refuse("session_not_found", refusal)
        })
    }

    fn message_refusal(&self, message: &str, err: HandlerError) -> HandlerError {
        match err.downcast_ref::<StoreError>() {
            Some(err) if err.is(Kind::PeerMessageNotFound) => not_found(message, "session").into(),
            Some(err) if err.is(Kind::PeerMessageNotNotified) => {
                let refusal = format!(
                    "message {} is still queued; read it after its notification lands",
                    quote(message)
                );
                refuse("message_not_notified", refusal).into()
            }
            _ => {
                self.logf(&format!("agent inbox: {err}"));
                "the peer message could not be read".into()
            }
        }
    }

    async fn agent_inbox_entry(
        self: &Arc<Self>,
        recipient: &Session,
        asked: &str,
    ) -> Result<InboxRead, HandlerError> {
        let addresses = self.inbox_addresses_of(recipient.id.as_str()).await;
        let mut addresses = addresses.map_err(|err| self.message_refusal(asked, err))?;
        let capture = quick_capture_inbox_id(recipient.profile_id.as_str(), asked);
        let stored = self.store.inbox_item(&capture).await;
        let stored = stored.map_err(|err| self.message_refusal(asked, err.into()))?;
        let message = stored.as_ref().map_or(asked, |stored| &stored.item.id);
        if stored
            .as_ref()
            .is_some_and(|stored| stored.item.kind == QUICK_CAPTURE)
        {
            let now = self.clock.wall();
            let profile = recipient.profile_id.clone();
            let read_fact = move |read: &attn_store::InboxItem| {
                vec![quick_capture_read(
                    profile.as_str(),
                    &read.item.source,
                    &read.read_at,
                )]
            };
            let read = self.store.read_inbox_item(
                message,
                recipient.id.as_str(),
                addresses,
                now,
                read_fact,
            );
            let (item, read_now) = read.await.map_err(|_| not_found(asked, "session"))?;
            let source = item.item.source;
            let store = self.store.for_profile(recipient.profile_id.as_str());
            let capture = store.quick_capture(&source).await;
            let capture = capture.map_err(|err| self.message_refusal(asked, err.into()))?;
            let after: Option<BoxFuture<()>> = read_now.then(|| {
                let (d, to) = (self.clone(), item.item.to.clone());
                Box::pin(async move {
                    d.announce_committed().await;
                    d.kick_inbox(&to);
                }) as BoxFuture<()>
            });
            let shown = AgentInboxItem {
                address: item.item.to.to_string(),
                item_id: source.clone(),
                kind: item.item.kind,
                source_id: Some(source),
                content: item.item.text,
                created_at: item.created_at,
                notified_at: item.notified_at,
                read_at: item.read_at,
                module: capture.module,
                attachments: Some(capture.attachments).filter(|all| !all.is_empty()),
                ..AgentInboxItem::default()
            };
            return Ok(InboxRead {
                result: AgentInboxBatchResult {
                    item: Some(shown),
                    ..AgentInboxBatchResult::default()
                },
                after,
                marked_read: read_now,
            });
        }
        let stored = self.store.peer_message_record(message).await;
        let stored = stored.map_err(|err| self.message_refusal(asked, err.into()))?;
        if stored.to.as_tender_of().is_some() {
            let reads = self.inbox_recipient(&stored.to).await;
            let reads = reads.map_err(|err| self.message_refusal(asked, err))?;
            if reads.holder.is_some_and(|holder| holder.id == recipient.id) {
                addresses.push(stored.to);
            }
        }
        let now = self.clock.wall();
        let read = self
            .store
            .read_peer_message(message, &recipient.id, addresses, now);
        let read = read.await;
        let (record, read_now) = read.map_err(|err| self.message_refusal(asked, err.into()))?;
        let result = AgentInboxBatchResult {
            message: Some(self.peer_message_result(&record).await),
            ..AgentInboxBatchResult::default()
        };
        if !read_now {
            return Ok(InboxRead {
                result,
                after: None,
                marked_read: false,
            });
        }
        if record.to.as_tender_of().is_some() {
            self.end_waits_on_read(&[attn_garden::inbox::Item {
                id: String::new(),
                to: record.to.clone(),
                kind: PEER_MESSAGE.into(),
                text: String::new(),
                hint: String::new(),
                source: String::new(),
                key: String::new(),
                notice: None,
            }])
            .await;
        }
        let (d, to) = (self.clone(), record.to);
        Ok(InboxRead {
            result,
            after: Some(Box::pin(async move { d.kick_inbox(&to) })),
            marked_read: true,
        })
    }

    async fn agent_inbox_batch(
        self: &Arc<Self>,
        recipient: &SessionID,
        limit: i64,
    ) -> Result<InboxRead, HandlerError> {
        let reading = async {
            let roles = self.lock_garden_roles().await;
            let addresses = self.inbox_addresses_of(recipient.as_str()).await?;
            for address in &addresses {
                self.discard_ineligible_bells(&roles, address).await?;
            }
            let now = self.clock.wall();
            let batch = self
                .store
                .read_inbox(addresses.clone(), recipient, limit, now);
            Ok::<_, HandlerError>((addresses, batch.await?))
        };
        let (addresses, batch) = reading.await.map_err(|err| {
            self.logf(&format!("agent inbox batch: session={recipient} err={err}"));
            HandlerError::from("the agent inbox could not be read")
        })?;
        let parties = self.parties_now().await;
        let tools = self.session_carries_agent_tools(recipient.as_str()).await;
        let some = |text: &str| Some(text.to_string()).filter(|text| !text.is_empty());
        let mut items = Vec::with_capacity(batch.deliveries.len());
        for delivery in &batch.deliveries {
            let (row, item) = (&delivery.item, &delivery.item.item);
            let sender = delivery.peer.as_ref().and_then(|peer| peer.sender.as_ref());
            let answered_at = sender.and_then(Actor::party);
            items.push(AgentInboxItem {
                address: item.to.to_string(),
                item_id: item.id.clone(),
                kind: item.kind.clone(),
                content: mailbox_item_content(delivery, tools),
                created_at: row.created_at.clone(),
                notified_at: row.notified_at.clone(),
                read_at: row.read_at.clone(),
                source_id: some(&item.source),
                hint: some(&item.hint),
                sender: sender.map(|sender| parties.actor(Some(sender))),
                reply_to: match answered_at {
                    Some(party) => Some(self.reply_to(&party).await),
                    None => None,
                },
                attachments: None,
                module: None,
            });
        }
        self.end_waits_on_read_deliveries(&batch.read).await;
        let marked_read = !items.is_empty();
        let mut result = AgentInboxBatchResult {
            items,
            remaining: batch.remaining as i64,
            ..AgentInboxBatchResult::default()
        };
        if marked_read && self.in_notification_run(recipient.as_str()).await {
            if self.quiet_notifications() {
                result.quiet_notifications = Some(true);
            } else if self.is_on(&PHONE_ACCESS_ENABLED) {
                result.phone_stays_silent = Some(true);
            }
        }
        let d = self.clone();
        Ok(InboxRead {
            result,
            after: Some(Box::pin(async move { d.kick_inboxes(&addresses) })),
            marked_read,
        })
    }

    async fn run_agent_msg_status(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: AgentMsgStatusArgs,
    ) -> Result<Then, HandlerError> {
        let message = args.message.trim();
        let (sender, whose) = match &caller.client {
            Some(client) => (Actor::client(&client.id[..]), "client"),
            None => {
                let session = self.mailbox_session(&caller).await?;
                (
                    self.party_of_session(session.id.as_str()).await.actor(),
                    "session",
                )
            }
        };
        let record = match self.store.peer_message_record(message).await {
            Ok(record) => Some(record),
            Err(err) => {
                if !err.is(Kind::PeerMessageNotFound) {
                    self.logf(&format!("agent msg status: id={message} err={err}"));
                }
                None
            }
        };
        let sent = record.filter(|record| record.message.sender.as_ref() == Some(&sender));
        let Some(record) = sent else {
            return Err(not_found(message, whose).into());
        };
        if caller.client.is_some()
            && self.address_profile(&record.to).await.as_ref() != Some(&caller.profile)
        {
            return Err(not_found(message, whose).into());
        }
        Then::answer(&self.peer_message_result(&record).await)
    }

    async fn address_profile(&self, address: &Address) -> Option<String> {
        let profile = if let Some(seed) = address.as_tender_of() {
            self.read_seed(seed).await.ok()?.0.profile_id
        } else if let Some(key) = address.as_member() {
            self.crew_member_keyed(key.as_str()).await?.profile_id
        } else {
            self.known_session_profile(address.as_session()?).await?
        };
        Some(profile).filter(|profile| !profile.is_empty())
    }

    async fn peer_message_result(&self, record: &PeerRecord) -> AgentPeerMessage {
        let message = &record.message;
        let some = |text: &str| Some(text.to_string()).filter(|text| !text.is_empty());
        let mut target = record.read_by.clone();
        if target.is_empty() {
            let holder = self.inbox_holder(&record.to).await;
            let addressed = || SessionID::new(record.to.as_session().unwrap_or_default());
            target = holder.map_or_else(addressed, |holder| holder.id);
        }
        let (sender, reply_to) = self.sender_words(message.sender.as_ref()).await;
        AgentPeerMessage {
            message_id: message.id.clone(),
            sender,
            reply_to: some(&reply_to),
            target_session_id: target.into_inner(),
            content: message.body.clone(),
            state: AgentMessageState::from_wire(record.state().as_str()),
            created_at: message.created_at.clone(),
            turn: (!message.turn.is_empty()).then(|| message.turn.clone()),
            delivered_as: (!record.delivered_as.is_empty()).then(|| record.delivered_as.clone()),
            as_user: message.as_user.then_some(true),
            notified_at: some(&record.notified_at),
            read_at: (record.state() == State::Read).then(|| record.read_at.clone()),
        }
    }

    /// How a sender is shown, and what answers them.
    async fn sender_words(&self, sender: Option<&Actor>) -> (ActorView, String) {
        let reply_to = match sender.and_then(Actor::party) {
            Some(party) => self.reply_to(&party).await,
            None => String::new(),
        };
        (self.parties_now().await.actor(sender), reply_to)
    }

    pub async fn peer_ring_text(&self, message: &Message, tools: bool) -> String {
        let event = match message.turn {
            attn_protocol::PeerTurn::Interrupt => "peer-message-interrupt",
            attn_protocol::PeerTurn::Steer | attn_protocol::PeerTurn::Unrecognized(_) => {
                "peer-message-steer"
            }
        };
        let (sender, reply_to) = self.sender_words(message.sender.as_ref()).await;
        let tools = tools.to_string();
        let origin = origin(&sender, &reply_to);
        let values = [
            ("origin", &origin[..]),
            ("message", &message.body),
            ("reply_to", &reply_to),
            ("agent_tools", &tools),
        ];
        render_text("session", event, &values)
    }
}

pub fn mailbox_item_content(delivery: &InboxDelivery, tools: bool) -> String {
    let item = &delivery.item.item;
    let text_or_hint = match item.text.is_empty() {
        true => &item.hint,
        false => &item.text,
    };
    match (&item.kind[..], &delivery.peer) {
        (SEED_UPDATE, _) => {
            let after = match delivery.item.after_seq {
                seq if seq > 0 => seq.to_string(),
                _ => String::new(),
            };
            let values = [
                ("seed_id", &item.source[..]),
                ("change", text_or_hint),
                ("after", &after),
                ("agent_tools", &tools.to_string()),
            ];
            render_text("session", "garden-update", &values)
        }
        (PEER_MESSAGE, Some(peer)) => peer.body.clone(),
        (NOTICE, _) => item.text.clone(),
        _ => text_or_hint.clone(),
    }
}

fn inbox_text(result: &AgentInboxBatchResult) -> String {
    if let Some(message) = &result.message {
        return peer_message_text(
            &message.sender,
            message.reply_to.as_deref().unwrap_or_default(),
            &message.content,
        );
    }
    if let Some(item) = &result.item {
        return item_text(item);
    }
    if result.items.is_empty() {
        return render_text("session", "inbox-empty", &[]);
    }
    let mut lines: Vec<String> = result.items.iter().map(item_text).collect();
    if result.remaining > 0 {
        let remaining = result.remaining.to_string();
        lines.push(render_text(
            "session",
            "inbox-more",
            &[("remaining", &remaining)],
        ));
    }
    if result.quiet_notifications == Some(true) {
        lines.push(render_text("session", "inbox-quiet", &[]));
    }
    if result.phone_stays_silent == Some(true) {
        lines.push(render_text("session", "inbox-phone-silent", &[]));
    }
    lines.join("\n")
}

fn item_text(item: &AgentInboxItem) -> String {
    let mut content = item.content.trim().to_string();
    if content.is_empty() {
        content = item.kind.clone();
        let source = item.source_id.as_deref().unwrap_or_default().trim();
        if !source.is_empty() {
            content += &format!(" {source}");
        }
    }
    match &item.kind[..] {
        QUICK_CAPTURE => quick_capture_text(
            &item.content,
            item.module.as_deref(),
            item.attachments.as_deref().unwrap_or_default(),
        ),
        NOTICE => content,
        PEER_MESSAGE => {
            let reply_to = item.reply_to.as_deref().unwrap_or_default();
            let sender = item.sender.clone().unwrap_or_default();
            peer_message_text(&sender, reply_to, &content)
        }
        _ => render_text("session", "inbox-item", &[("content", &content)]),
    }
}

fn peer_message_text(sender: &ActorView, reply_to: &str, content: &str) -> String {
    let origin = origin(sender, reply_to);
    let values = [
        ("origin", &origin[..]),
        ("message", content),
        ("reply_to", reply_to),
    ];
    render_text("session", "peer-message", &values)
}

fn origin(sender: &ActorView, reply_to: &str) -> String {
    match sender.name.trim() {
        "" => reply_to.into(),
        name => name.into(),
    }
}
