use std::sync::{Arc, Weak};
use std::time::SystemTime;

use attn_harness::Error;
use attn_harness::harness::{
    Choice, Compaction, Events, ModelCall, Move, PickTurn, Prompt, Reach, Receipt, Reporter,
    SaidPages, StartedConversation, ToolUse, TurnEvent, TurnUse,
};
use attn_protocol::{
    ChatUnreadMessage, ChatUnreadReturnMessage, ClaudeModReachChange, ClaudeModReachReportMessage,
    InboxRingOutcome, InboxRingRecord, InboxRingSettleMessage, PeerTurn,
};
use attn_rt::CancelCtx;
use attn_transcript::sessioncost::Observation;
use futures_util::future::BoxFuture;

use crate::prelude::*;
use attnd_base::daemon::ephemeral_fact::EphemeralFact;
use attnd_base::sessions::harness_events::refused;
use attnd_state::daemon::Daemon;

pub struct HarnessEvents {
    pub daemon: Weak<Daemon>,
}

impl HarnessEvents {
    fn d(&self) -> Arc<Daemon> {
        let daemon = self.daemon.upgrade();
        daemon.expect("a harness reports while its daemon runs")
    }
}

impl Events for HarnessEvents {
    fn turn<'a>(
        &'a self,
        from: &'a Reporter,
        at: SystemTime,
        event: TurnEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.d().turn_reported(from, at, event).await })
    }

    fn compacting<'a>(
        &'a self,
        from: &'a Reporter,
        active: bool,
        trigger: &'a str,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.d().compacting_reported(from, active, trigger).await })
    }

    fn prompt<'a>(
        &'a self,
        from: &'a Reporter,
        at: SystemTime,
        prompt: Prompt,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.d().prompt_reported(from, at, prompt).await })
    }

    fn tool<'a>(&'a self, session: &'a str, used: ToolUse) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move { self.d().tool_reported(session, used).await })
    }

    fn usage<'a>(
        &'a self,
        session: &'a str,
        source: &'a str,
        root: bool,
        observations: Vec<Observation>,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if let Some(monitor) = self.d().session_monitor(session) {
                monitor
                    .report_server_usage(source, root, observations)
                    .await;
            }
        })
    }

    fn said<'a>(&'a self, session: &'a str, text: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.d().report_linked_files(session, text).await })
    }

    fn replied<'a>(&'a self, session: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let d = self.d();
            d.harness_reported(session).await;
            d.publish_ephemeral(EphemeralFact::SessionAssistantWindowChanged {
                session: session.into(),
            })
            .await;
        })
    }

    fn logged(&self, session: &str) {
        self.d().messages_may_be_new(session);
    }

    fn log_ended<'a>(&'a self, session: &'a str, log: &'a dyn SaidPages) -> BoxFuture<'a, bool> {
        Box::pin(async move { self.d().read_last_messages(session, log).await })
    }

    fn named<'a>(&'a self, session: &'a str, title: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if let Some(monitor) = self.d().session_monitor(session) {
                monitor.report_harness_title(title).await;
            }
        })
    }

    fn pick_failure<'a>(
        &'a self,
        session: &'a str,
        failure: Option<attn_harness::chatlog::FailureKind>,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if let Some(monitor) = self.d().session_monitor(session) {
                let kind = failure.map(|kind| kind.to_string()).unwrap_or_default();
                monitor.report_pick_failure(&kind).await;
            }
        })
    }

    fn moved<'a>(&'a self, from: &'a Reporter, to: Move) -> BoxFuture<'a, Option<Receipt>> {
        Box::pin(async move {
            let d = self.d();
            let moved = match from {
                Reporter::Terminal(terminal) => d.conversation_moved(terminal.as_str(), to).await,
                Reporter::Session(session) => {
                    d.resume_id_reported(session.as_str(), &to.conversation)
                        .await
                }
            };
            moved.unwrap_or_else(|err| Some(refused(err)))
        })
    }

    fn started(&self, started: StartedConversation) -> BoxFuture<'_, Option<Receipt>> {
        Box::pin(async move { self.d().start_server_conversation(started).await })
    }

    fn ended<'a>(&'a self, session: &'a str) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move { self.d().close_ended_agent(session).await })
    }

    fn compaction<'a>(&'a self, session: &'a str, compaction: Compaction) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.d().compaction_reported(session, compaction) })
    }

    fn model_called<'a>(
        &'a self,
        session: &'a str,
        at: SystemTime,
        call: ModelCall,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.d().model_called(session, at, call).await })
    }

    fn returned<'a>(
        &'a self,
        session: &'a str,
        id: &'a str,
        text: &'a str,
        turn: TurnUse,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.d().return_input(session, id, text, turn) })
    }

    fn settled<'a>(
        &'a self,
        delivery: &'a str,
        ring: InboxRingRecord,
        placed: bool,
        taken_as: Option<PeerTurn>,
        done: Box<dyn FnOnce() + Send>,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let d = self.d();
            let settled = InboxRingSettleMessage {
                delivery_id: delivery.into(),
                outcome: if placed {
                    InboxRingOutcome::Placed
                } else {
                    InboxRingOutcome::Returned
                },
                ring,
                taken_as,
                ..InboxRingSettleMessage::default()
            };
            d.enqueue_home_report(settled, Some(Box::new(|_| done())));
        })
    }

    fn unread<'a>(
        &'a self,
        session: &'a str,
        messages: Vec<ChatUnreadMessage>,
        done: Box<dyn FnOnce() + Send>,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let returned = ChatUnreadReturnMessage {
                session_id: attn_protocol::SessionID::new(session),
                messages,
                ..ChatUnreadReturnMessage::default()
            };
            let done = |taken: bool| {
                if taken {
                    done();
                }
            };
            self.d().enqueue_home_report(returned, Some(Box::new(done)));
        })
    }

    fn reach<'a>(&'a self, session: &'a str, reach: Reach) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let d = self.d();
            let missed_poll = !reach.up && !reach.reason.is_empty();
            let mut report = ClaudeModReachReportMessage {
                session_id: attn_protocol::SessionID::new(session),
                change: ClaudeModReachChange::Changed,
                ..ClaudeModReachReportMessage::default()
            };
            if missed_poll {
                report.change = ClaudeModReachChange::FirstPollMissed;
                report.reason = Some(reach.reason);
            }
            d.enqueue_home_report(report, None);
            if missed_poll {
                return;
            }
            d.place_returned(session);
            if !reach.up {
                d.kick_compacting_close(session);
            }
        })
    }

    fn reloaded<'a>(&'a self, session: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.d().place_returned(session) })
    }

    fn pick_turn<'a>(&'a self, session: &'a str) -> BoxFuture<'a, PickTurn> {
        Box::pin(async move {
            let turn = self.d().chats.picking.lock(session.to_string()).await;
            Box::new(turn) as PickTurn
        })
    }

    fn left<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        to: Choice,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move { self.d().chat_left(ctx, session, &to).await })
    }

    fn switch_failed<'a>(&'a self, session: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.d().chat_switch_failed(session).await })
    }
}
