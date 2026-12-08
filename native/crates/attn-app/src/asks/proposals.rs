//! Answers an artifact proposes for the ask it was opened from, with `window.attn.answer`: the
//! app checks each against the ask and only shows it, as the artifact and the version the calling
//! document loaded proposed it. A proposal fills a question the person has not touched, or one
//! still holding the page's earlier proposal; otherwise it waits beside the person's own answer,
//! while its page is on screen, for them to take, and taking it keeps their answer to restore.
//! Nothing is sent until the person sends.

use attn_protocol::{Ask, AskAnswerArtifact, AskQuestion};
use rune::TextEdit;

use super::{Answer, Kind, questions};
use crate::State;
use crate::browser::{Proposal as Asked, Proposed};

pub(crate) const NOT_FROM_AN_ASK: &str = "this page was not opened from an ask";

const NOT_SHOWN: &str = "this page is no longer shown";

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

    /// The proposal as the person reads it.
    pub(crate) fn said(&self) -> String {
        match &self.answer {
            Proposed::Choice(label) => label.clone(),
            Proposed::Text(text) => quoted(text),
        }
    }
}

/// What the artifact's page did with a question's answer.
#[derive(Default)]
pub(crate) struct FromPage {
    /// The proposal the answer took, filled or taken, until the person changes it.
    took: Option<Proposal>,
    /// The page's proposal waiting beside the person's own answer.
    waiting: Option<Proposal>,
    /// The person's own answer that taking a proposal replaced.
    mine: Option<Mine>,
    /// The person changed or cleared the answer: the page's proposals no longer fill it.
    theirs: bool,
}

/// The person's own answer, as they left it.
pub(crate) struct Mine {
    picked: Vec<String>,
    condition: Option<String>,
    other: String,
    text: String,
}

impl Mine {
    /// The answer as the person reads it.
    pub(crate) fn said(&self) -> String {
        let written = [self.condition.as_ref(), Some(&self.other), Some(&self.text)]
            .into_iter()
            .flatten();
        (self.picked.iter().cloned())
            .chain(written.filter(|w| !w.trim().is_empty()).map(|w| quoted(w)))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

fn quoted(text: &str) -> String {
    format!("“{}”", text.trim())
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
        (self.from_page.took.as_ref()).filter(|p| self.holds(&p.answer))
    }

    /// The page's proposal waiting beside the person's answer, while `on_screen`, the artifact
    /// and version the ask's panel shows, is the page that proposed it and the person's answer
    /// differs from it.
    pub(crate) fn waiting(&self, on_screen: Option<(&str, u32)>) -> Option<&Proposal> {
        (self.from_page.waiting.as_ref()).filter(|p| {
            on_screen == Some((p.artifact.as_str(), p.version)) && !self.holds(&p.answer)
        })
    }

    /// The person's own answer the proposal the answer holds replaced, for them to restore.
    pub(crate) fn replaced(&self) -> Option<&Mine> {
        self.taken().and(self.from_page.mine.as_ref())
    }

    /// The person changed the answer: once it no longer holds the page's proposal, the answer is
    /// theirs and the proposal waits beside it again.
    pub(crate) fn changed_by_person(&mut self) {
        if self.taken().is_some() {
            return;
        }
        self.from_page.theirs = true;
        self.from_page.mine = None;
        if let Some(took) = self.from_page.took.take() {
            self.from_page.waiting = Some(took);
        }
    }

    fn fill(&mut self, kind: Kind, proposal: Proposal) {
        match &proposal.answer {
            Proposed::Choice(label) => {
                self.replace_picks(kind, vec![label.clone()]);
                self.other = TextEdit::default();
            }
            Proposed::Text(text) => self.text = super::rewritten(&self.text, text.clone()),
        }
        self.from_page.took = Some(proposal);
        self.from_page.waiting = None;
    }

    fn mine(&self) -> Mine {
        Mine {
            picked: self.picked.clone(),
            condition: self.condition.as_ref().map(|c| c.text.clone()),
            other: self.other.text.clone(),
            text: self.text.text.clone(),
        }
    }

    fn put_back(&mut self, kind: Kind, mine: Mine) {
        self.replace_picks(kind, mine.picked);
        self.condition = mine.condition.map(TextEdit::new);
        self.other = super::rewritten(&self.other, mine.other);
        self.text = super::rewritten(&self.text, mine.text);
    }
}

/// The document at `url` in the panel's page proposed an answer to the ask it was opened from:
/// shown when it is the artifact on screen and the question takes it, else refused with why, for
/// the artifact's own script to read.
pub(crate) fn proposed(state: &mut State, url: &str, asked: Asked) -> Result<(), String> {
    let page = super::artifacts::page(url).ok_or(NOT_FROM_AN_ASK)?;
    let (ask_id, version) = super::panel::loaded(state, &page).ok_or(NOT_SHOWN)?;
    let ask = (state.facts.asks.iter())
        .find(|a| a.id == ask_id)
        .ok_or(NOT_FROM_AN_ASK)?;
    let question = question_of(ask, &asked.question)?;
    let kind = Kind::of(question);
    let answer = checked(question, kind, asked.answer)?;
    let version = version.ok_or("the artifact's page has not loaded yet")?;
    let key = question.key.clone();
    let proposal = Proposal {
        answer,
        artifact: page.id,
        version,
    };
    let answer_of = state.answer(&ask_id, &key);
    if answer_of.taken().is_some() || (answer_of.blank() && !answer_of.from_page.theirs) {
        answer_of.fill(kind, proposal);
    } else {
        answer_of.from_page.waiting = Some(proposal);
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

/// The artifact and version the panel of `ask` shows while the ask is on screen.
pub(crate) fn on_screen(state: &State, ask: &str) -> Option<(String, u32)> {
    let (shown, artifact, version) = super::panel::shown_artifact_of_ask(state)?;
    (shown == ask).then_some((artifact, version?))
}

fn kind_of(state: &State, ask: &str, key: &str) -> Option<Kind> {
    (state.facts.asks.iter())
        .find(|a| a.id == ask)
        .and_then(|a| questions(a).find(|q| q.key == key))
        .map(Kind::of)
}

/// The person takes the proposal waiting for a question in place of their own answer, which
/// they may restore.
pub(crate) fn take(state: &mut State, ask: &str, key: &str) {
    let (Some(kind), Some(on_screen)) = (kind_of(state, ask, key), on_screen(state, ask)) else {
        return;
    };
    let answer = state.answer(ask, key);
    let Some(proposal) = answer.waiting(Some((&on_screen.0, on_screen.1))).cloned() else {
        return;
    };
    let mine = (!answer.blank()).then(|| answer.mine());
    answer.fill(kind, proposal);
    answer.from_page.mine = mine;
}

/// The person restores their own answer the proposal they took replaced; the proposal waits
/// beside it again.
pub(crate) fn restore(state: &mut State, ask: &str, key: &str) {
    let Some(kind) = kind_of(state, ask, key) else {
        return;
    };
    let answer = state.answer(ask, key);
    if answer.replaced().is_none() {
        return;
    }
    let (Some(mine), Some(took)) = (answer.from_page.mine.take(), answer.from_page.took.take())
    else {
        return;
    };
    answer.put_back(kind, mine);
    answer.from_page.waiting = Some(took);
    answer.from_page.theirs = true;
}

/// Whether an answer of `ask` holds a proposal of the artifact's page.
pub(crate) fn holds_any(state: &State, ask: &str) -> bool {
    (state.window.asks.drafts.get(ask))
        .is_some_and(|draft| draft.answers.values().any(|a| a.taken().is_some()))
}
