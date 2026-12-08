//! Answers an artifact proposes for the ask it was opened from, with `window.attn.answer`: the
//! app checks each against the ask and only shows it. A proposal fills a question the person left
//! empty, or still holding the artifact's earlier proposal; otherwise it waits beside the person's
//! own answer for them to take. Nothing is sent until the person sends.

use attn_protocol::{Ask, AskAnswer, AskAnswerArtifact, AskQuestion};

use super::{Answer, Kind, questions};
use crate::State;
use crate::browser::{Proposal as Asked, Proposed};

pub(crate) const NOT_FROM_AN_ASK: &str = "this page was not opened from an ask";

/// What an artifact proposed for a question, and the artifact and version that proposed it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Proposal {
    pub(crate) answer: Proposed,
    pub(crate) artifact: String,
    pub(crate) version: u32,
}

impl Proposal {
    pub(crate) fn seen(&self) -> AskAnswerArtifact {
        AskAnswerArtifact {
            artifact_id: self.artifact.clone(),
            version: i64::from(self.version),
        }
    }

    /// The proposal a saved answer took, which it still holds.
    pub(super) fn restored(saved: &AskAnswer) -> Option<Proposal> {
        let seen = saved.artifact.as_ref()?;
        let answer = match (saved.picked.as_slice(), &saved.text) {
            ([label], None) => Proposed::Choice(label.clone()),
            ([], Some(text)) => Proposed::Text(text.clone()),
            _ => return None,
        };
        Some(Proposal {
            answer,
            artifact: seen.artifact_id.clone(),
            version: u32::try_from(seen.version).ok()?,
        })
    }

    /// The proposal as the person reads it.
    pub(crate) fn said(&self) -> String {
        match &self.answer {
            Proposed::Choice(label) => label.clone(),
            Proposed::Text(text) => format!("“{}”", text.trim()),
        }
    }
}

impl Answer {
    fn holds(&self, proposed: &Proposed) -> bool {
        match proposed {
            Proposed::Choice(label) => {
                self.picked == [label.as_str()] && self.other.text.trim().is_empty()
            }
            Proposed::Text(text) => self.text.text.trim() == text.trim(),
        }
    }

    fn blank(&self) -> bool {
        self.picked.is_empty()
            && self.other.text.trim().is_empty()
            && self.text.text.trim().is_empty()
    }

    /// The proposal the answer holds as the artifact proposed it.
    pub(crate) fn taken(&self) -> Option<&Proposal> {
        self.proposal.as_ref().filter(|p| self.holds(&p.answer))
    }

    /// The proposal the person's own answer differs from, which they may take instead.
    pub(crate) fn offered(&self) -> Option<&Proposal> {
        (self.proposal.as_ref()).filter(|p| !self.blank() && !self.holds(&p.answer))
    }

    fn take(&mut self, kind: Kind) {
        let Some(proposal) = self.proposal.clone() else {
            return;
        };
        match proposal.answer {
            Proposed::Choice(label) => {
                self.replace_picks(kind, vec![label]);
                self.other = rune::TextEdit::default();
            }
            Proposed::Text(text) => self.text = super::rewritten(&self.text, text),
        }
    }
}

/// The artifact on screen proposed an answer to the ask it was opened from: shown when the ask is
/// open and the question takes it, else refused with why, for the artifact's own script to read.
pub(crate) fn proposed(state: &mut State, asked: Asked) -> Result<(), String> {
    let (ask_id, artifact, version) =
        super::panel::shown_artifact_of_ask(state).ok_or(NOT_FROM_AN_ASK)?;
    let ask = (state.facts.asks.iter())
        .find(|a| a.id == ask_id)
        .ok_or(NOT_FROM_AN_ASK)?;
    let question = question_of(ask, &asked.question)?;
    let kind = Kind::of(question);
    let answer = checked(question, kind, asked.answer)?;
    let version = version.ok_or("the artifact's page has not loaded yet")?;
    let key = question.key.clone();
    let answer_of = state.answer(&ask_id, &key);
    let fills = answer_of.blank() || answer_of.taken().is_some();
    answer_of.proposal = Some(Proposal {
        answer,
        artifact,
        version,
    });
    if fills {
        answer_of.take(kind);
    }
    Ok(())
}

fn question_of<'a>(ask: &'a Ask, key: &str) -> Result<&'a AskQuestion, String> {
    if ask.reply.is_some() {
        return Err("the ask this page was opened from is already answered".to_owned());
    }
    let keys: Vec<&str> = questions(ask).map(|q| q.key.as_str()).collect();
    if keys.is_empty() {
        return Err("the ask this page was opened from asks no questions".to_owned());
    }
    (questions(ask).find(|q| q.key == key)).ok_or_else(|| {
        format!(
            "the ask has no question {key:?}; its questions are {}",
            listed(keys)
        )
    })
}

fn checked(question: &AskQuestion, kind: Kind, answer: Proposed) -> Result<Proposed, String> {
    let key = &question.key;
    match (kind, answer) {
        (Kind::One | Kind::Any, Proposed::Choice(label)) => {
            if question.choices.iter().any(|c| c.label == label) {
                return Ok(Proposed::Choice(label));
            }
            let labels = question.choices.iter().map(|c| c.label.as_str());
            Err(format!(
                "question {key} has no choice {label:?}; its choices are {}",
                listed(labels)
            ))
        }
        (Kind::Text | Kind::Number, Proposed::Text(text)) if text.trim().is_empty() => {
            Err(format!("the answer to question {key} has no text"))
        }
        (Kind::Number, Proposed::Text(text)) => match super::number_error(question, &text) {
            Some(why) => Err(format!("question {key}: {why}")),
            None => Ok(Proposed::Text(text)),
        },
        (Kind::Text, Proposed::Text(text)) => Ok(Proposed::Text(text)),
        (Kind::One | Kind::Any, Proposed::Text(_)) => {
            Err(format!("question {key} takes a choice: pass choice"))
        }
        (Kind::Text | Kind::Number, Proposed::Choice(_)) => {
            Err(format!("question {key} takes a written answer: pass text"))
        }
        (Kind::File | Kind::Unknown, _) => {
            Err(format!("question {key} takes no answer from a page"))
        }
    }
}

fn listed<'a>(items: impl IntoIterator<Item = &'a str>) -> String {
    (items.into_iter())
        .map(|item| format!("{item:?}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The person takes the proposal for a question in place of their own answer.
pub(crate) fn take(state: &mut State, ask: &str, key: &str) {
    let Some(question) = (state.facts.asks.iter())
        .find(|a| a.id == ask)
        .and_then(|a| questions(a).find(|q| q.key == key))
    else {
        return;
    };
    let kind = Kind::of(question);
    state.answer(ask, key).take(kind);
}
