use super::stream::StreamStep;
use super::wire::{ANSWERED, Command, Message, ModelRef};

const TOO_OLD: &str = "this attnx is too old to write a summary, so it needs an update";

impl StreamStep<'_> {
    /// Asks what waits to be asked beside the conversation, once attnx has nothing to do.
    pub(super) async fn ask_beside(&mut self) {
        let rests = !self.stream.turn.open && self.stored.is_empty();
        if !rests || self.st.ending() || self.st.switching() {
            return;
        }
        let Some(question) = self.st.question() else {
            return;
        };
        if self.config.conversation == 0 {
            return self.st.answered_beside(&question.id, Err(TOO_OLD.into()));
        }
        self.send(&Command::AskBeside {
            request: question.id.clone(),
            question: question.text.clone(),
        });
        self.st.asked(question);
    }

    pub(super) fn answered_beside(&mut self, message: Message) {
        if let Some(runs) = ModelRef::of(&self.st.applied.model) {
            let used = message.usage.tokens();
            self.st.spent_beside(&message.request, runs.model, &used);
        }
        let answer = match message.status == ANSWERED {
            true => Ok(message.text),
            false => Err(format!("attnx wrote no summary: {}", message.why)),
        };
        self.st.answered_beside(&message.request, answer);
    }
}
