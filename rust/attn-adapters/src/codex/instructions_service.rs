//! How a conversation is read, asked about and quoted, for `session instructions`.

use std::collections::HashMap;
use std::sync::LazyLock;

use attn_protocol::{EvidenceExcerpt, SessionID, SessionInstructionsResult};
use attn_rt::gojson;
use attn_rt::golang::text::to_lower;
use attn_transcript::prompts::render_text;
use regex::Regex;
use sha2::{Digest, Sha256};

use super::instructions::Source;

pub const MODEL: &str = "gpt-5.6-luna";
pub const CONVERSATION_MAX: usize = 120_000;
pub const ANSWER_SCHEMA: &str = r#"{"type":"object","properties":{"answer":{"type":"string"},"evidence":{"type":"array","items":{"type":"object","properties":{"turn_id":{"type":"string"},"quote":{"type":"string"}},"required":["turn_id","quote"],"additionalProperties":false}}},"required":["answer","evidence"],"additionalProperties":false}"#;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConversationTurn {
    pub id: String,
    pub author: String,
    pub text: String,
    pub timestamp: String,
}

gojson::from_json! {
    #[derive(Clone, PartialEq)]
    pub struct ModelAnswer {
        pub answer: String,
        pub evidence: Vec<CandidateEvidence>,
    }

    #[derive(Clone, PartialEq)]
    pub struct CandidateEvidence {
        pub turn_id: String,
        pub quote: String,
    }

    struct Record {
        timestamp: String,
        #[serde(rename = "type")]
        kind: String,
        payload: Payload,
    }

    struct Payload {
        #[serde(rename = "type")]
        kind: String,
        message: String,
    }
}

pub fn fingerprint(snapshot: &[u8]) -> String {
    let sum = Sha256::digest(snapshot);
    let digits = sum.iter().map(|byte| format!("{byte:02x}"));
    format!("sha256:{}", digits.collect::<String>())
}

pub fn instructions_prompt(
    question: &str,
    turns: &[ConversationTurn],
    before: &[String],
) -> String {
    let said = turns.iter().map(|turn| {
        let ConversationTurn {
            id, author, text, ..
        } = turn;
        format!("[{id} {author}] {text}\n")
    });
    let retry = !before.is_empty();
    let values = [
        ("question", question),
        ("conversation", &said.collect::<String>()),
        ("errors", &before.join("\n- ")),
        ("retry", &retry.to_string()),
    ];
    render_text("session-instructions", "question", &values)
}

/// None when the text is no structured answer.
pub fn parse_model_answer(text: &str) -> Option<ModelAnswer> {
    gojson::read(text.trim().as_bytes())
}

pub fn result_from_candidate(
    answer: &ModelAnswer,
    source: Source<'_>,
    effort: &str,
    turns: &[ConversationTurn],
) -> SessionInstructionsResult {
    let at = |id: &str| turns.iter().position(|turn| turn.id == id);
    let mut evidence: Vec<_> = answer.evidence.iter().collect();
    evidence.sort_by_key(|item| at(&item.turn_id));
    let evidence = evidence.into_iter().map(|item| {
        let turn = at(&item.turn_id).map(|at| turns[at].clone());
        let turn = turn.unwrap_or_default();
        let timestamp = turn.timestamp.trim();
        EvidenceExcerpt {
            quote: exact_quote(&turn.text, &item.quote).into(),
            timestamp: (!timestamp.is_empty()).then(|| timestamp.into()),
            turn_id: turn.id,
            author: turn.author,
        }
    });
    SessionInstructionsResult {
        answer: safe_answer(&answer.answer),
        evidence: evidence.collect(),
        session_id: SessionID::new(source.session),
        transcript_path: source.path.into(),
        transcript_fingerprint: source.fingerprint.into(),
        model: MODEL.into(),
        reasoning_effort: effort.into(),
    }
}

/// None when no line is a record.
pub fn project_codex_conversation(raw: &[u8]) -> Option<Vec<ConversationTurn>> {
    let records = raw.split(|byte| *byte == b'\n').filter_map(gojson::read);
    let mut turns: Option<Vec<ConversationTurn>> = None;
    for record in records {
        let Record {
            timestamp,
            kind,
            payload,
        } = record;
        let turns = turns.get_or_insert_default();
        let author = match (&kind[..], &payload.kind[..]) {
            ("event_msg", "user_message") => "user",
            ("event_msg", "agent_message") => "assistant",
            _ => continue,
        };
        let text = payload.message.trim();
        if !text.is_empty() {
            turns.push(ConversationTurn {
                id: format!("turn-{}", turns.len() + 1),
                author: author.into(),
                text: text.into(),
                timestamp,
            });
        }
    }
    turns
}

/// What is wrong with the answer, and whether its shape is.
pub fn validate_candidate(
    candidate: &ModelAnswer,
    question: &str,
    turns: &[ConversationTurn],
) -> (Vec<String>, bool) {
    let answer = safe_answer(&candidate.answer);
    let mut wrong: Vec<String> = Vec::new();
    if answer.is_empty() {
        wrong.push("answer was empty".into());
    }
    if candidate.evidence.is_empty() {
        wrong.push("evidence was missing".into());
    }
    let malformed = !wrong.is_empty();
    let by_id: HashMap<&str, &ConversationTurn> =
        turns.iter().map(|turn| (&turn.id[..], turn)).collect();
    let mut from_user = false;
    for evidence in &candidate.evidence {
        match by_id.get(&evidence.turn_id[..]) {
            None => wrong.push("an evidence turn id was not found".into()),
            Some(turn) if !unique_quote_match(&turn.text, &evidence.quote) => {
                wrong.push("an evidence quote was not uniquely found".into());
            }
            Some(turn) => from_user |= turn.author == "user",
        }
    }
    if requires_user_evidence(question, &answer) && !from_user {
        wrong.push("a user-instructions question needs user evidence".into());
    }
    (wrong, malformed)
}

fn requires_user_evidence(question: &str, answer: &str) -> bool {
    !to_lower(answer.trim()).starts_with("unclear.")
        && !is_explicit_speech_reporting_question(question)
}

static EXPLICIT_SPEECH_REPORTING_QUESTION: LazyLock<Regex> = LazyLock::new(|| {
    let pattern = r"^(?:(?:did|does|do|has|have)\s+(?:the\s+)?(?:agent|assistant|codex)|what\s+(?:did|does|has|have)\s+(?:the\s+)?(?:agent|assistant|codex))\s+(?:say|said|tell|told|write|wrote|state|stated|claim|claimed|report|reported)\b|^(?:is|was|were)\s+(?:the\s+)?(?:agent|assistant|codex)\s+(?:saying|writing|stating|claiming|reporting)\b";
    let as_go_reads = pattern
        .replace(r"\s", r"[\t\n\f\r ]")
        .replace(r"\b", r"(?-u:\b)");
    Regex::new(&as_go_reads).expect("the pattern is valid")
});

pub fn is_explicit_speech_reporting_question(question: &str) -> bool {
    EXPLICIT_SPEECH_REPORTING_QUESTION.is_match(&to_lower(question.trim()))
}

pub fn unique_quote_match(text: &str, hint: &str) -> bool {
    let hint = hint.trim();
    if hint.is_empty() {
        return false;
    }
    if text.matches(hint).count() == 1 {
        return true;
    }
    let (text, hint) = (normalize(text), normalize(hint));
    !hint.is_empty() && text.matches(&hint).count() == 1
}

fn normalize(value: &str) -> String {
    let mut normal = String::with_capacity(value.len());
    let mut space = false;
    for c in to_lower(value).chars() {
        let c = match c {
            '“' | '”' | '„' | '‟' => '"',
            '‘' | '’' | '‚' | '‛' => '\'',
            c => c,
        };
        if c.is_whitespace() {
            space = !normal.is_empty();
            continue;
        }
        if std::mem::take(&mut space) {
            normal.push(' ');
        }
        normal.push(c);
    }
    normal
}

fn exact_quote<'a>(text: &'a str, hint: &'a str) -> &'a str {
    match text.contains(hint) {
        true => hint,
        false => text,
    }
}

pub fn safe_answer(value: &str) -> String {
    let shown = value.chars().filter_map(|c| match c {
        '\n' | '\t' => Some(' '),
        c => (!c.is_control()).then_some(c),
    });
    let shown: String = shown.collect();
    let answer = shown.trim();
    match &to_lower(answer)[..] {
        "yes" => "Yes.".into(),
        "no" => "No.".into(),
        "unclear" => "Unclear.".into(),
        _ => answer.into(),
    }
}
