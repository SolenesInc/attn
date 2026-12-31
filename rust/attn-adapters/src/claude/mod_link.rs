use std::sync::Arc;
use std::time::Duration;

use attn_claude_sdk::claudemod;
use attn_foundation::protocol::RefusedError;
use attn_harness::Error;
use attn_harness::harness::{
    Conversation, Custody, Host, Input, Outcome, SessionFacts, TurnUse, Voice,
};
use attn_protocol::go_values::REFUSAL_WRONG_STATE;
use attn_rt::golang::duration_string;
use attn_rt::{CancelCtx, clock, pausepoint};
use futures_util::future::BoxFuture;

use super::claudemod::{CLAUDE_MOD_NOT_CONNECTED, ClaudeMod, Delivery};

const ACK_WAIT: Duration = Duration::from_secs(10);

const ENQUEUING: &str = "claude-mod-enqueuing";

pub(super) struct ClaudeConversation {
    pub(super) host: Arc<dyn Host>,
    pub(super) link: Arc<ClaudeMod>,
    pub(super) facts: SessionFacts,
}

impl Conversation for ClaudeConversation {
    fn deliver<'a>(&'a self, ctx: &'a CancelCtx, input: Input) -> BoxFuture<'a, Custody> {
        Box::pin(self.hand(ctx, input, false))
    }

    fn compact<'a>(&'a self, ctx: &'a CancelCtx, input: Input) -> BoxFuture<'a, Custody> {
        Box::pin(self.hand(ctx, input, true))
    }

    fn can_compact(&self) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async move {
            if self
                .host
                .sessions()
                .channel_up(self.facts.session.as_str())
                .await
            {
                return Ok(());
            }
            let refusal = format!(
                "{CLAUDE_MOD_NOT_CONNECTED}, so attn has no way to compact it; close without --compact, or try again once the mod has connected"
            );
            Err(RefusedError::new(REFUSAL_WRONG_STATE, refusal).into())
        })
    }
}

/// Input that waits for the mod's answer. Dropping it takes the input back.
struct Waiting<'a> {
    link: &'a ClaudeMod,
    terminal: &'a str,
    delivery: Arc<Delivery>,
    answered: bool,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        if !self.answered {
            self.link.forget(self.terminal, &self.delivery);
        }
    }
}

impl ClaudeConversation {
    async fn hand(&self, ctx: &CancelCtx, input: Input, compact: bool) -> Custody {
        let (link, terminal) = (&self.link, self.facts.terminal.as_str());
        if !link.reachable(terminal) {
            return not_connected(compact);
        }
        let steers_as_the_user = input.turn == TurnUse::Steer && input.voice == Voice::User;
        let answers_the_question = input.asked_in_turn && input.turn != TurnUse::Interrupt;
        if steers_as_the_user || (input.pending_approval && !answers_the_question) {
            return Custody {
                outcome: Outcome::NotMine,
                ..Custody::default()
            };
        }
        let deferred = |reason| Custody {
            reason,
            ..Custody::default()
        };
        let id = input.id.clone();
        let session = self.facts.session.clone();
        let (delivery, answered) = Delivery::new(session, input, compact);
        pausepoint::at(ENQUEUING).await;
        if !link.enqueue(terminal, delivery.clone()) {
            return deferred(format!(
                "claude mod: terminal {terminal} stopped polling before taking input {id}, send it again"
            ));
        }
        let mut waiting = Waiting {
            link,
            terminal,
            delivery,
            answered: false,
        };
        let clock = self.host.clock();
        let mut tripwire = clock.new_timer(claudemod::ACK_TIMER, ACK_WAIT);
        let _hold_again = clock::let_go(ctx);
        tokio::select! {
            biased;
            Ok(custody) = answered => {
                waiting.answered = true;
                custody
            }
            _ = tripwire.fired() => {
                let wait = duration_string(ACK_WAIT);
                deferred(format!("claude mod: max_ack_wait={wait}; no answer for input {id}"))
            }
            ended = ctx.done() => deferred(format!("claude mod: input {id}: {ended}")),
        }
    }
}

fn not_connected(compact: bool) -> Custody {
    match compact {
        true => Custody {
            outcome: Outcome::Rejected,
            reason: format!("{CLAUDE_MOD_NOT_CONNECTED}, so attn has no way to compact it"),
            ..Custody::default()
        },
        false => Custody {
            reason: format!(
                "{CLAUDE_MOD_NOT_CONNECTED}, and attn sends Claude input only through it; send it again once the mod has connected"
            ),
            ..Custody::default()
        },
    }
}
