//! Which conversation the agent in a terminal says it is in.

use std::sync::Arc;

use attn_harness::Error;
use attn_harness::harness::{Move, Receipt};
use attn_rt::pausepoint;
use attn_session_monitor::{ConversationObservation, ConversationProposal, ConversationReceipt};

use crate::daemon::Daemon;
use crate::pausepoints;

type Proposed = (Option<Arc<ConversationReceipt>>, bool);

fn waits(receipt: Arc<ConversationReceipt>) -> Receipt {
    Box::new(move |ctx| Box::pin(async move { receipt.wait(&ctx).await }))
}

fn observed(moved: Move) -> (ConversationObservation, String) {
    let observation = ConversationObservation {
        native_id: moved.conversation,
        transcript_path: moved.path,
        forked: moved.forked,
    };
    (observation, moved.run)
}

impl Daemon {
    /// None when nobody has to wait for the move.
    pub async fn conversation_moved(
        self: &Arc<Self>,
        terminal: &str,
        moved: Move,
    ) -> Result<Option<Receipt>, Error> {
        if moved.server_confirmed {
            self.conversation_in(terminal, moved).await;
            return Ok(None);
        }
        let receipt = self.propose_move(terminal, moved).await?;
        Ok(receipt.filter(|receipt| receipt.must_wait()).map(waits))
    }

    async fn propose_move(
        self: &Arc<Self>,
        terminal: &str,
        moved: Move,
    ) -> Result<Option<Arc<ConversationReceipt>>, Error> {
        let mut terminal = terminal.to_string();
        let native = moved.conversation.clone();
        if let Some(caller) = self.resolve_caller(&terminal).await {
            if caller.view.is_empty() {
                self.logf(&format!(
                    "agent conversation: no terminal shows the conversation of {terminal}"
                ));
                return Ok(None);
            }
            terminal = caller.view;
        }
        let session = self.session_in_terminal(&terminal).await;
        if moved.path.is_empty() && !self.server_owns(&session).await {
            self.logf(&format!(
                "agent conversation: ignored pathless observation terminal={terminal} native={native}"
            ));
            return Ok(None);
        }
        if let Some(row) = self.store.session(&session).await {
            self.admit_conversation(&row, &native).await?;
        }
        let held = self.store.session_conversation(&session).await.native_id;
        if !held.is_empty() && held != native {
            pausepoint::at(pausepoints::CONVERSATION_OBSERVED).await;
        }
        match self.conversation_in(&terminal, moved).await {
            (receipt, true) => Ok(receipt),
            (_, false) => Err("conversation observation could not be saved".into()),
        }
    }

    async fn conversation_in(self: &Arc<Self>, terminal: &str, moved: Move) -> Proposed {
        let session = self.session_in_terminal(terminal).await;
        let (observation, mut run) = observed(moved);
        if run.is_empty() && !terminal.is_empty() {
            run = self.backend.runtime_lifecycle(terminal).unwrap_or_default();
        }
        let Some(monitor) = self.monitor_in_terminal(terminal, &session).await else {
            return (None, false);
        };
        let proposal = ConversationProposal::Observed;
        monitor
            .propose_conversation(observation, proposal, terminal, &run)
            .await
    }
}
