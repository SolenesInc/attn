//! ACP has no request for a question beside the conversation, and a copy of the session would read none of it from the
//! prompt cache. So the question is a turn of the agent's session, and attn keeps the turn out of the chat's log.

use std::collections::HashMap;

use attn_harness::Error;
use attn_network::acp::{
    CancelParams, ContentBlock, ContentChunk, METHOD_SESSION_CANCEL, METHOD_SESSION_PROMPT,
    METHOD_SET_CONFIG_OPTION, Message, NoResult, PromptParams, PromptResult, STOP_END_TURN,
    TOOL_COMPLETED, TOOL_READ, TOOL_SEARCH, ToolCall, UPDATE_AGENT_MESSAGE_CHUNK, UPDATE_TOOL_CALL,
    notification,
};

use super::handler::{Fx, used};

/// What attn waits for while the agent answers beside the chat. No run of the chat waits for that.
pub(super) const PROMPT_BESIDE: &str = "session/prompt beside";

/// What the agent said to a question so far.
#[derive(Default)]
pub(super) struct Answering {
    question: String,
    message: String,
    text: String,
    /// The calls it made meanwhile, which the chat does not show.
    calls: HashMap<String, ToolCall>,
    /// The first of them that did more than read.
    ran: String,
    cancelled: bool,
}

/// Says in the agent's own words why there is no summary.
pub(super) fn wrote_none(name: &str, err: &NoResult) -> String {
    let why = match err {
        NoResult::Refused(refused) => &refused.message,
        NoResult::Unreadable(why) => why,
    };
    format!("{name} wrote no summary: {why}")
}

impl Fx<'_> {
    pub(super) fn answers_beside(&self) -> bool {
        self.waiting(&[PROMPT_BESIDE]).is_some()
    }

    /// Asks what waits to be asked, once the agent has nothing to do, and stops an answer that nobody waits for.
    pub(super) async fn ask_beside(&mut self) -> Result<(), Error> {
        if let Some(asked) = self.waiting(&[PROMPT_BESIDE]) {
            let question = asked.input.clone();
            return self.stop_unwanted(question);
        }
        let busy = self.h.turn.open
            || !self.stored.is_empty()
            || self
                .waiting(&[METHOD_SESSION_PROMPT, METHOD_SET_CONFIG_OPTION])
                .is_some();
        if busy || !self.is_set_up() || self.st.ending().await || self.st.switching() {
            return Ok(());
        }
        let Some(question) = self.st.question() else {
            return Ok(());
        };
        let params = PromptParams {
            session_id: self.session.clone(),
            prompt: vec![ContentBlock::text(&question.text)],
        };
        self.call_as(PROMPT_BESIDE, METHOD_SESSION_PROMPT, &params, &question.id)?;
        self.h.answering = Answering {
            question: question.id.clone(),
            ..Answering::default()
        };
        self.st.asked(question);
        Ok(())
    }

    /// Gives up on what waits to be asked, as no agent that knows the conversation can answer it.
    pub(super) fn leave_unasked(&mut self, why: String) {
        if let Some(question) = self.st.question() {
            self.st.answered_beside(&question.id, Err(why));
        }
    }

    fn stop_unwanted(&mut self, question: String) -> Result<(), Error> {
        let stops = self.h.answering.question == question && self.h.answering.cancelled;
        if stops || self.st.awaits(&question) {
            return Ok(());
        }
        self.h.answering = Answering {
            question,
            ..Answering::default()
        };
        self.cancel_beside()
    }

    fn cancel_beside(&mut self) -> Result<(), Error> {
        self.h.answering.cancelled = true;
        let params = CancelParams {
            session_id: self.session.clone(),
        };
        self.st.send(notification(METHOD_SESSION_CANCEL, &params)?);
        Ok(())
    }

    /// Stops an agent that did something nobody asked for and the chat does not show. A call counts once it completed: an
    /// agent can say that a call runs before it asks for permission, as OpenCode 2.4.5 does (a live chat on 2026-12-27).
    pub(super) fn called_beside(&mut self, kind: &str, update: &ToolCall) -> Result<(), Error> {
        let calls = &mut self.h.answering.calls;
        if kind == UPDATE_TOOL_CALL {
            calls.insert(update.tool_call_id.clone(), ToolCall::default());
        }
        let Some(call) = calls.get_mut(&update.tool_call_id) else {
            return Ok(());
        };
        call.kind = update.kind.clone().or(call.kind.take());
        call.title = update.title.clone().or(call.title.take());
        let reads = matches!(call.kind.as_deref(), Some(TOOL_READ | TOOL_SEARCH));
        let completed = update.status.as_deref() == Some(TOOL_COMPLETED);
        if reads || !completed || self.h.answering.cancelled {
            return Ok(());
        }
        let title = call.title.take().unwrap_or_default();
        self.h.answering.ran = title.lines().next().unwrap_or("a tool").into();
        self.cancel_beside()
    }

    /// Keeps the words of the newest message, as an agent can say what it is about to do in one before it.
    pub(super) fn said_beside(&mut self, kind: &str, chunk: &ContentChunk) {
        if kind != UPDATE_AGENT_MESSAGE_CHUNK || chunk.content.kind != "text" {
            return;
        }
        let answering = &mut self.h.answering;
        if answering.message != chunk.message_id {
            answering.message.clone_from(&chunk.message_id);
            answering.text.clear();
        }
        answering.text += &chunk.content.text;
    }

    pub(super) fn answered_beside(&mut self, message: &Message, question: &str) {
        let said = std::mem::take(&mut self.h.answering);
        let name = &self.h.chat.harness().def().harness.display_name;
        let ran = Some(said.ran).filter(|ran| !ran.is_empty() && said.question == question);
        let answer = match message.decode_result::<PromptResult>() {
            Err(err) => Err(wrote_none(name, &err)),
            Ok(result) => {
                let states_cost = self
                    .h
                    .usage
                    .as_ref()
                    .is_some_and(|usage| usage.cost.is_some());
                if let Some(tokens) = result.usage.as_ref().filter(|_| !states_cost) {
                    self.st
                        .spent_beside(question, self.paid_model(), &used(tokens));
                }
                let whole = said.question == question && result.stop_reason == STOP_END_TURN;
                let text = said.text.trim();
                (whole && !text.is_empty())
                    .then(|| text.to_string())
                    .ok_or_else(|| format!("{name} wrote no summary"))
            }
        };
        let answer = match ran {
            Some(ran) => Err(format!("{name} ran {ran} instead of writing a summary")),
            None => answer,
        };
        self.st.answered_beside(question, answer);
    }
}
