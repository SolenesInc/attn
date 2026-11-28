use rune::{El, col, row};

use super::block::{Block, Kind};
use crate::Tokens;
use crate::system::{IconSize, Said, Space, Type, door, glyph, words};

/// Where a step of a [`Checklist`] stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepMark {
    Pending,
    Running,
    Done,
    Failed,
}

impl StepMark {
    fn named(self) -> &'static str {
        match self {
            StepMark::Pending => "to do",
            StepMark::Running => "running",
            StepMark::Done => "done",
            StepMark::Failed => "failed",
        }
    }
}

struct Step {
    key: String,
    said: Said,
    mark: StepMark,
    time: Option<String>,
    warning: Option<Said>,
}

/// A run's steps in order, one to a line: a mark for where each stands, its name, and its time
/// at the line's end. A step can carry a warning under its name.
pub struct Checklist {
    key: String,
    label: String,
    steps: Vec<Step>,
}

impl Checklist {
    /// `label` names the list for assistive tools.
    pub fn new(key: impl Into<String>, label: impl Into<String>) -> Checklist {
        Checklist {
            key: key.into(),
            label: label.into(),
            steps: Vec::new(),
        }
    }

    /// A step named `said` that stands at `mark`, with how long it took or has run.
    pub fn step(
        mut self,
        key: impl Into<String>,
        said: impl Into<Said>,
        mark: StepMark,
        time: Option<String>,
    ) -> Self {
        self.steps.push(Step {
            key: key.into(),
            said: said.into(),
            mark,
            time,
            warning: None,
        });
        self
    }

    /// What holds the last step up, under its name.
    pub fn warning(mut self, said: impl Into<Said>) -> Self {
        if let Some(step) = self.steps.last_mut() {
            step.warning = Some(said.into());
        }
        self
    }

    pub fn build(self, t: &Tokens) -> Block {
        let list = col().key(self.key).role("list").label(self.label).w_full();
        Block::new(
            Kind::List,
            door::gap(list, Space::S8).children(self.steps.into_iter().map(|step| line(step, t))),
        )
    }
}

fn line(step: Step, t: &Tokens) -> El {
    let (mark, ink) = match step.mark {
        StepMark::Pending => (
            glyph(crate::glyph::CIRCLE_OPEN, IconSize::Small, t.text_dimmed),
            t.text_tertiary,
        ),
        StepMark::Running => (
            glyph(crate::glyph::CIRCLE_DOT, IconSize::Small, t.accent),
            t.text_primary,
        ),
        StepMark::Done => (
            glyph(crate::glyph::CHECK, IconSize::Small, t.success),
            t.text_secondary,
        ),
        StepMark::Failed => (
            glyph(crate::glyph::TIMES, IconSize::Small, t.error),
            t.text_primary,
        ),
    };
    let label = format!("{}, {}", step.said.text(), step.mark.named());
    let name = col().grow(1.0).shrink().min_w(0.0).child(
        words(step.said, Type::Body, ink)
            .key(format!("{}.name", step.key))
            .truncate()
            .min_w(0.0),
    );
    let name = match step.warning {
        Some(warning) => door::gap(name, Space::S2).child(
            words(warning, Type::Small, t.warning)
                .key(format!("{}.warning", step.key))
                .wrap(),
        ),
        None => name,
    };
    let time = step.time.map(|time| {
        words(time, Type::Mono, t.text_tertiary)
            .key(format!("{}.time", step.key))
            .a11y_hidden()
    });
    door::gap(
        row()
            .key(step.key)
            .role("listitem")
            .label(label)
            .w_full()
            .items_start(),
        Space::S8,
    )
    .child(mark.a11y_hidden())
    .child(name)
    .children(time)
}
