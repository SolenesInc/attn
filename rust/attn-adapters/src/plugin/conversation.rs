use std::sync::Arc;
use std::time::Duration;

use attn_harness::Error;
use attn_harness::harness::{
    Conversation, Custody, Input, Outcome, PluginDriver, SessionFacts, TurnUse, Voice,
    no_compaction,
};
use attn_rt::CancelCtx;
use attn_rt::golang::quote;
use futures_util::future::{BoxFuture, ready};

use super::wire::{DeliverParams, DeliverResult};
use super::{DIRECT, Source, declares};

const DELIVER_TIMEOUT: Duration = Duration::from_secs(15);

const DELIVER: &str = "driver.deliver_message";
const COMPACT: &str = "driver.compact";

pub(super) struct PluginConversation {
    pub(super) src: Arc<Source>,
    pub(super) facts: SessionFacts,
    /// The driver that the session runs on, while its plugin is connected.
    pub(super) driver: Option<PluginDriver>,
}

fn deferred(reason: String) -> Custody {
    Custody {
        reason,
        ..Custody::default()
    }
}

impl Conversation for PluginConversation {
    fn deliver<'a>(&'a self, _: &'a CancelCtx, input: Input) -> BoxFuture<'a, Custody> {
        Box::pin(async move {
            if input.turn != TurnUse::Queue {
                let agent = &self.facts.harness;
                return Custody {
                    outcome: Outcome::Rejected,
                    reason: format!(
                        "the {agent} plugin driver cannot steer or interrupt a running turn"
                    ),
                    ..Custody::default()
                };
            }
            self.request(DELIVER, input).await
        })
    }

    fn compact<'a>(&'a self, _: &'a CancelCtx, input: Input) -> BoxFuture<'a, Custody> {
        Box::pin(self.request(COMPACT, input))
    }

    fn can_compact(&self) -> BoxFuture<'_, Result<(), Error>> {
        let can = self.facts.route == DIRECT && self.declares("compaction");
        let answer = match can {
            true => Ok(()),
            false => Err(no_compaction(&self.facts.harness).into()),
        };
        Box::pin(ready(answer))
    }
}

impl PluginConversation {
    fn declares(&self, capability: &str) -> bool {
        let driver = self.driver.as_ref();
        driver.is_some_and(|driver| declares(driver, capability))
    }

    async fn request(&self, method: &str, input: Input) -> Custody {
        let facts = &self.facts;
        let question_safe = self.declares("safe_during_question") && input.asked_in_turn;
        if input.pending_approval && !question_safe {
            return Custody {
                outcome: Outcome::NotMine,
                ..Custody::default()
            };
        }
        let owner = quote(&facts.run_owner);
        if facts.route != DIRECT || !self.declares("message_delivery") {
            let run = &facts.run;
            return deferred(format!(
                "plugin {owner} is unavailable for direct input to run {run}"
            ));
        }
        let mut params = DeliverParams {
            terminal: facts.terminal.clone(),
            run_id: facts.run.clone(),
            input_id: input.id,
            text: input.text,
            ..DeliverParams::default()
        };
        let attributed = self.declares("attributed_input");
        if attributed || method == COMPACT {
            if facts.conversation.is_empty() {
                let why = "the driver has not reported its native conversation";
                return deferred(why.into());
            }
            params.conversation_id.clone_from(&facts.conversation);
        }
        if attributed {
            params.voice = match input.voice {
                Voice::Attn => "attn",
                Voice::User => "user",
            };
        }
        if method == COMPACT && !self.declares("compaction") {
            return deferred("the plugin compaction handler is unavailable".into());
        }
        let (ctx, _within_the_limit) = CancelCtx::background().with_timeout(DELIVER_TIMEOUT);
        let answered = self.src.call(&ctx, &facts.run_owner, method, &params).await;
        let result: DeliverResult = match answered {
            Ok(result) => result,
            Err(err) => {
                return Custody {
                    uncertain: true,
                    ..deferred(format!("deliver message via plugin {owner}: {err}"))
                };
            }
        };
        if result.ok {
            return Custody {
                outcome: Outcome::Taken,
                at: Some(self.src.host.clock().wall()),
                ..Custody::default()
            };
        }
        let for_good = ["rejected", "target_ended"].contains(&&result.status[..]);
        let session = &facts.session;
        Custody {
            outcome: match for_good {
                true => Outcome::Rejected,
                false => Outcome::Deferred,
            },
            reason: match result.reason.is_empty() {
                true => {
                    format!("plugin {owner} declined message delivery for session {session}")
                }
                false => result.reason,
            },
            ..Custody::default()
        }
    }
}
