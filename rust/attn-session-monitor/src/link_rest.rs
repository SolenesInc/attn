use std::sync::Arc;

use attn_harness::sessionstate::{Claim, Observation, Source};

use crate::evidence::record_agent_stopped;
use crate::registry::{Locked, Monitor};
use crate::state::LinkTurn;

impl Monitor {
    /// Leaves the state of a session whose harness owns it to the resolver, from the stop of a turn that left work running
    /// in the background until the harness reports its next turn. The session counts as parked on that work unless a
    /// verdict on the stop says otherwise.
    pub async fn rest_link(
        self: &Arc<Self>,
        turn: &LinkTurn,
        running: bool,
        classifies: bool,
    ) -> bool {
        let at = self.registry.host.clock().wall();
        let mut changed = false;
        let rested = self.change_evidence(
            |_, locked| !locked.take_link_turn(turn) && !locked.restates_rest(turn),
            |e, locked| {
                changed = locked.state.failure != turn.failure;
                locked.state.failure.clone_from(&turn.failure);
                e.terminal.last_movement = Some(at);
                if running {
                    locked.link_rests = true;
                    record_agent_stopped(e);
                    e.conversation.turn_ever_opened = true;
                    e.conversation.last_harness_event = None;
                    e.conversation.last_classifier = Some(Observation {
                        source: Source::HarnessEvent,
                        claim: Claim::Parked,
                        detail: String::new(),
                        observed_at: at,
                    });
                    e.terminal.last_busy_at = locked.state.since;
                    e.conversation.prompt_idle_at = Some(at);
                    e.conversation.background_work = true;
                    e.conversation.background_ended_at = None;
                    if classifies {
                        e.conversation.classifying_since = Some(at);
                    }
                } else if locked.link_rests {
                    e.conversation.background_work = false;
                    e.conversation.background_ended_at = Some(at);
                }
            },
        );
        let rested = rested.await;
        if changed {
            let view = self.lock().view();
            self.publish(view).await;
        }
        rested
    }
}

impl Locked<'_> {
    /// Accepts the turn a restarted daemon already recorded, whose rest it no longer knows.
    fn restates_rest(&self, turn: &LinkTurn) -> bool {
        !self.link_rests && self.run_record.id == turn.run && self.run_record.sequence == turn.seq
    }

    pub(crate) fn take_link_turn(&mut self, turn: &LinkTurn) -> bool {
        let next = !turn.run.is_empty()
            && self.run_record.id == turn.run
            && self.run_record.sequence < turn.seq;
        if next {
            self.run_record.sequence = turn.seq;
        }
        next
    }
}
