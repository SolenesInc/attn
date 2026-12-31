use std::collections::HashMap;
use std::time::Duration;

use attn_harness::Error;
use attn_harness::harness::{
    Compaction, CompactionResult, Custody, Host, Input, Outcome, SessionFacts, SessionID,
};
use attn_rt::CancelCtx;
use serde_json::{Value, json};

const START_LIMIT: Duration = Duration::from_secs(30);

/// A compaction that Codex was asked for, until its conversation is idle again.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodexCompaction {
    pub session: SessionID,
    pub delivery: String,
    active: bool,
}

/// The compactions of one app-server, by conversation.
#[derive(Debug, Default)]
pub struct Compactions(HashMap<String, CodexCompaction>);

impl Compactions {
    pub fn arm(&mut self, conversation: &str, session: &str, delivery: &str) {
        let armed = CodexCompaction {
            session: SessionID::new(session),
            delivery: delivery.into(),
            active: false,
        };
        self.0.insert(conversation.into(), armed);
    }

    pub fn disarm(&mut self, conversation: &str) {
        self.0.remove(conversation);
    }

    /// Takes the conversation's new status. Gives the compaction that ended with it.
    pub fn step(&mut self, conversation: &str, status: &str) -> Option<CodexCompaction> {
        let compaction = self.0.get_mut(conversation)?;
        match status {
            "active" => compaction.active = true,
            "idle" if compaction.active => return self.0.remove(conversation),
            _ => {}
        }
        None
    }
}

/// The shared app-server, as far as a compaction needs it.
pub trait CompactingCodex: Send + Sync {
    type Server: Send + Sync;
    type Resumed: ResumedConversation;

    /// The profile's server, started if it does not run, and connected.
    fn control(
        &self,
        ctx: &CancelCtx,
        profile: &str,
    ) -> impl Future<Output = Result<Self::Server, Error>> + Send;

    /// Subscribes to the conversation, until `unsubscribe`.
    fn resume(
        &self,
        ctx: &CancelCtx,
        server: &Self::Server,
        session: &str,
        conversation: &str,
    ) -> impl Future<Output = Result<Self::Resumed, Error>> + Send;

    fn compactions<R>(server: &Self::Server, work: impl FnOnce(&mut Compactions) -> R) -> R;
}

pub trait ResumedConversation: Send + Sync {
    /// The type in Codex's status of the conversation, such as "active".
    fn status(&self) -> &str;

    fn call(&self, method: &str, params: Value) -> impl Future<Output = Result<(), Error>> + Send;

    fn unsubscribe(self) -> impl Future<Output = ()> + Send;
}

pub async fn compact<C: CompactingCodex>(
    host: &dyn Host,
    codex: &C,
    target: &SessionFacts,
    input: &Input,
) -> Custody {
    if input.pending_approval {
        return Custody {
            outcome: Outcome::NotMine,
            ..Custody::default()
        };
    }
    let placed = place(host, codex, target, input).await;
    if let Err(why) = placed {
        let failed = Compaction {
            input: input.id.clone(),
            result: CompactionResult::Failed,
            reason: why.to_string(),
            turn_unknown: true,
        };
        host.events()
            .compaction(target.session.as_str(), failed)
            .await;
    } else if let Ok(Placed::Busy) = placed {
        let conversation = &target.conversation;
        return Custody {
            reason: format!("busy: shared Codex conversation {conversation} is running a turn"),
            ..Custody::default()
        };
    }
    Custody {
        outcome: Outcome::Taken,
        at: Some(host.clock().wall()),
        ..Custody::default()
    }
}

enum Placed {
    Asked,
    Busy,
}

async fn place<C: CompactingCodex>(
    host: &dyn Host,
    codex: &C,
    target: &SessionFacts,
    input: &Input,
) -> Result<Placed, Error> {
    let (session, conversation) = (&target.session, &target.conversation);
    if conversation.is_empty() {
        return Err("the shared Codex session has no conversation yet".into());
    }
    let (ctx, _limit) = CancelCtx::background().with_timeout(START_LIMIT);
    let server = codex.control(&ctx, &target.profile).await?;
    let resumed = codex
        .resume(&ctx, &server, session.as_str(), conversation)
        .await?;
    let placed = match resumed.status() {
        "active" => Placed::Busy,
        _ => {
            C::compactions(&server, |armed| {
                armed.arm(conversation, session.as_str(), &input.id)
            });
            let params = json!({"threadId": conversation});
            if let Err(err) = resumed.call("thread/compact/start", params).await {
                C::compactions(&server, |armed| armed.disarm(conversation));
                let failed = Compaction {
                    input: input.id.clone(),
                    result: CompactionResult::Failed,
                    reason: format!("thread/compact/start: {err}"),
                    turn_unknown: false,
                };
                host.events().compaction(session.as_str(), failed).await;
            }
            Placed::Asked
        }
    };
    resumed.unsubscribe().await;
    Ok(placed)
}
