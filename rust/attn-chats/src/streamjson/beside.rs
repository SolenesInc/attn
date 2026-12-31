//! Claude Code answers a side_question from what its session holds, runs no tool for it, and keeps nothing of it. The SDK
//! does not declare the request. Receipt (2.1.358, 2026-12-27): asked to write a file, it said that it had no tools, in
//! default, auto and bypassPermissions alike, and the next turn knew nothing of the question.

use attn_claude_sdk::claudesdk::{OutboundRequest, Raw};
use attn_rt::gojson::from_json;
use serde::Serialize;

use super::effects::{Fx, read};

pub(super) const BESIDE_REF: &str = "beside/";

const NO_ANSWER: &str = "Claude Code wrote no summary";

#[derive(Serialize)]
struct SideQuestionRequest {
    question: String,
}

impl OutboundRequest for SideQuestionRequest {
    const SUBTYPE: &'static str = "side_question";
}

from_json! {
    struct SideAnswer {
        response: Option<String>,
        /// The CLI wrote the response itself, because the model gave none.
        synthetic: bool,
    }
}

pub(super) fn side_answer(answer: Option<Raw>) -> Result<String, String> {
    let answer: SideAnswer = answer.and_then(|raw| read(raw.get())).unwrap_or_default();
    let written = answer.response.filter(|_| !answer.synthetic);
    let written = written.map(|text| text.trim().to_string());
    written
        .filter(|text| !text.is_empty())
        .ok_or_else(|| NO_ANSWER.into())
}

impl Fx<'_> {
    pub(super) fn rests(&self) -> bool {
        let has_nothing_to_do = self.s.core.ready() && !self.m.turn.open && self.stored.is_empty();
        has_nothing_to_do && !self.refused && !self.st.ending() && !self.st.switching()
    }

    /// Asks what waits to be asked beside the conversation, once the agent has nothing to do.
    pub(super) async fn ask_beside(&mut self) {
        if !self.rests() {
            return;
        }
        let Some(question) = self.st.question() else {
            return;
        };
        let request = SideQuestionRequest {
            question: question.text.clone(),
        };
        let reference = [BESIDE_REF, &question.id].concat();
        self.feed(self.call_core(reference, request.into())).await;
        self.st.asked(question);
    }
}
