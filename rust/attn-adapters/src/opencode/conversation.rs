use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use attn_harness::Error;
use attn_harness::harness::{
    Compaction, CompactionResult, Conversation, Custody, Input, Lifetime, Outcome, SessionFacts,
    SessionID, TurnUse, Voice, typed_conversation,
};
use attn_rt::golang::duration_string;
use attn_rt::{CancelCtx, random};
use futures_util::future::BoxFuture;

use super::api::{Endpoint, Message};
use super::harness::{Runtime, digest, profile_label};
use super::server::{CALL_LIMIT, Held, START_LIMIT};

/// interruptLimit in Go: a tripwire, as a 2.5.1 server ended an interrupted turn within 50 ms in the probe.
const INTERRUPT_LIMIT: Duration = Duration::from_secs(10);
const IDLE_POLL: Duration = Duration::from_millis(50);
/// How far back a delivery looks for its own message before it interrupts a turn again.
const RECENT_MESSAGES: usize = 50;

struct InServer {
    r: Arc<Runtime>,
    profile: String,
    session: SessionID,
    id: String,
}

/// A compaction that the server has not told the end of.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct PendingCompaction {
    pub profile: String,
    pub session: SessionID,
    pub input: String,
}

pub(super) fn of(r: &Arc<Runtime>, facts: &SessionFacts) -> Box<dyn Conversation> {
    if facts.lifetime != Some(Lifetime::InServer)
        || facts.conversation.is_empty()
        || facts.profile.is_empty()
    {
        let refusal =
            "this OpenCode session has no conversation in its profile's OpenCode server to compact";
        return typed_conversation(Some(refusal.into()));
    }
    Box::new(InServer {
        r: r.clone(),
        profile: facts.profile.clone(),
        session: facts.session.clone(),
        id: facts.conversation.clone(),
    })
}

pub(super) fn message_id(input: &str) -> String {
    let digest = match input {
        "" => digest(&random::hex(16), 12),
        input => digest(input, 12),
    };
    format!("msg_attn{digest}")
}

fn deferred(reason: String) -> Custody {
    Custody {
        reason,
        ..Custody::default()
    }
}

impl Conversation for InServer {
    fn deliver<'a>(&'a self, ctx: &'a CancelCtx, input: Input) -> BoxFuture<'a, Custody> {
        Box::pin(async move {
            if input.pending_approval {
                return Custody {
                    outcome: Outcome::NotMine,
                    ..Custody::default()
                };
            }
            let (ctx, _limit) = ctx.with_timeout(START_LIMIT);
            let Held { at, lease } = match self.r.reach_held(&ctx, &self.profile).await {
                Ok(held) => held,
                Err(err) => return self.unreached(&err),
            };
            let placed = self.place(&ctx, &at, &input).await;
            let custody = match placed {
                Ok(took_as) => self.taken(took_as),
                Err(err) => deferred(format!(
                    "deliver to OpenCode conversation {}: {err}",
                    self.id
                )),
            };
            drop(lease);
            custody
        })
    }

    fn compact<'a>(&'a self, ctx: &'a CancelCtx, input: Input) -> BoxFuture<'a, Custody> {
        Box::pin(async move {
            let (ctx, _limit) = ctx.with_timeout(START_LIMIT);
            let Held { at, lease } = match self.r.reach_held(&ctx, &self.profile).await {
                Ok(held) => held,
                Err(err) => return self.unreached(&err),
            };
            let custody = self.compact_at(&ctx, &at, input.id).await;
            drop(lease);
            custody
        })
    }

    fn can_compact(&self) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async { Ok(()) })
    }
}

impl InServer {
    fn unreached(&self, err: &Error) -> Custody {
        let profile = profile_label(&self.profile);
        deferred(format!("reach profile {profile}'s OpenCode server: {err}"))
    }

    fn taken(&self, took_as: TurnUse) -> Custody {
        Custody {
            outcome: Outcome::Taken,
            at: Some(self.r.host.clock().wall()),
            took_as,
            ..Custody::default()
        }
    }

    async fn place(&self, ctx: &CancelCtx, at: &Endpoint, input: &Input) -> Result<TurnUse, Error> {
        let id = message_id(&input.id);
        let running = {
            let (ctx, _limit) = ctx.with_timeout(CALL_LIMIT);
            at.active(&ctx).await?.contains(&self.id)
        };
        let (mut took, mut delivery) = (TurnUse::Queue, "queue");
        match input.turn {
            TurnUse::Steer if running => (took, delivery) = (TurnUse::Steer, "steer"),
            TurnUse::Interrupt if running => {
                took = TurnUse::Interrupt;
                if self.placed(ctx, at, &id).await? {
                    return Ok(took);
                }
                self.interrupt(ctx, at).await?;
            }
            _ => {}
        }
        let message = Message {
            id,
            text: input.text.clone(),
            resume: true,
            delivery,
        };
        let (ctx, _limit) = ctx.with_timeout(CALL_LIMIT);
        match input.voice {
            Voice::Attn => at.synthetic(&ctx, &self.id, &message).await?,
            Voice::User => at.prompt(&ctx, &self.id, &message).await?,
        }
        Ok(took)
    }

    /// Whether an earlier delivery placed the message.
    async fn placed(&self, ctx: &CancelCtx, at: &Endpoint, id: &str) -> Result<bool, Error> {
        let (ctx, _limit) = ctx.with_timeout(CALL_LIMIT);
        let waiting = at.inbox(&ctx, &self.id).await?;
        if waiting.iter().any(|item| item.id == id) {
            return Ok(true);
        }
        let recent = at
            .messages(&ctx, &self.id, "desc", "", "", RECENT_MESSAGES)
            .await?;
        Ok(recent.data.iter().any(|message| message.id == id))
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "it polls a server until its turn ends"
    )]
    async fn interrupt(&self, ctx: &CancelCtx, at: &Endpoint) -> Result<(), Error> {
        {
            let (ctx, _limit) = ctx.with_timeout(CALL_LIMIT);
            at.interrupt(&ctx, &self.id).await?;
        }
        let (ctx, _limit) = ctx.with_timeout(INTERRUPT_LIMIT);
        while at.active(&ctx).await?.contains(&self.id) {
            if ctx.wait(tokio::time::sleep(IDLE_POLL)).await.is_err() {
                let limit = duration_string(INTERRUPT_LIMIT);
                return Err(format!("the interrupted turn did not end within {limit}").into());
            }
        }
        Ok(())
    }

    async fn compact_at(&self, ctx: &CancelCtx, at: &Endpoint, input: String) -> Custody {
        let (ctx, _limit) = ctx.with_timeout(CALL_LIMIT);
        let running = match at.active(&ctx).await {
            Ok(running) => running.contains(&self.id),
            Err(err) => {
                return deferred(format!(
                    "read whether OpenCode conversation {} runs a turn: {err}",
                    self.id
                ));
            }
        };
        if running {
            let reason = "the conversation runs a turn".to_string();
            let sessions = self.r.host.sessions();
            let holder = sessions.holder(&self.profile, &self.id).await;
            if holder.is_empty() {
                return deferred(reason);
            }
            let busy = Compaction {
                input,
                result: CompactionResult::Busy,
                reason,
                ..Compaction::default()
            };
            self.r.host.events().compaction(&holder, busy).await;
            return self.taken(TurnUse::Queue);
        }
        let pending = PendingCompaction {
            profile: self.profile.clone(),
            session: self.session.clone(),
            input: input.clone(),
        };
        self.r.compacting(&self.id, pending);
        if let Err(err) = at.compact(&ctx, &self.id, &message_id(&input)).await {
            self.r.compacted_if(&self.id, &input);
            return deferred(format!("compact OpenCode conversation {}: {err}", self.id));
        }
        self.taken(TurnUse::Queue)
    }
}

impl Runtime {
    pub fn compacting(&self, conversation: &str, pending: PendingCompaction) {
        self.compacts.lock().insert(conversation.into(), pending);
    }

    /// Takes the compaction that the conversation waits for.
    pub fn compacted(&self, conversation: &str) -> Option<PendingCompaction> {
        self.compacts.lock().remove(conversation)
    }

    /// `compacted`, unless another compaction took its place.
    pub fn compacted_if(&self, conversation: &str, input: &str) -> Option<PendingCompaction> {
        let mut compacts = self.compacts.lock();
        if compacts.get(conversation)?.input != input {
            return None;
        }
        compacts.remove(conversation)
    }

    pub fn profile_compacts(&self, profile: &str) -> BTreeMap<String, PendingCompaction> {
        let mut compacts = self.compacts.lock().clone();
        compacts.retain(|_, pending| pending.profile == profile);
        compacts
    }

    pub fn take_profile_compacts(&self, profile: &str) -> BTreeMap<String, PendingCompaction> {
        let mut compacts = self.compacts.lock();
        let (taken, kept) = std::mem::take(&mut *compacts)
            .into_iter()
            .partition(|(_, pending)| pending.profile == profile);
        *compacts = kept;
        taken
    }
}
