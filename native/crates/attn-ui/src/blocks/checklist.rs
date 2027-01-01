use rune::{Color, El, ScrollSpec, col, row};
use rune_kit::ScrollBar;

use super::block::{Block, Kind};
use crate::Tokens;
use crate::colors::{READS, mix_srgb, moved_until_it_reads};
use crate::system::{IconSize, Radius, Said, Size, Space, Type, door, glyph, words};

/// The lines of an error its well shows before it scrolls, so a long log leaves what follows the
/// steps in sight.
const ERROR_LINES: f32 = 12.0;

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
    error: Option<(String, String)>,
}

/// A run's steps in order, one to a line: a mark for where each stands, its name, and its time
/// at the line's end. A step can carry a warning under its name, and a failed one its error.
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
            error: None,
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

    /// Why the last step failed, under its name in a well keyed `key`, read exactly as given.
    pub fn error(mut self, key: impl Into<String>, error: impl Into<String>) -> Self {
        if let Some(step) = self.steps.last_mut() {
            step.error = Some((key.into(), error.into()));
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
            glyph(crate::glyph::TIMES, IconSize::Regular, t.error),
            t.error,
        ),
    };
    let mark = row()
        .w(IconSize::Regular.pt())
        .h(door::line_height(Type::Body))
        .center()
        .child(mark.a11y_hidden());
    let label = format!("{}, {}", step.said.text(), step.mark.named());
    let name = col().grow(1.0).shrink().min_w(0.0).child(
        words(step.said, Type::Body, ink)
            .key(format!("{}.name", step.key))
            .truncate()
            .min_w(0.0),
    );
    let name = door::gap(name, Space::S4)
        .children(step.warning.map(|warning| {
            words(warning, Type::Small, t.warning)
                .key(format!("{}.warning", step.key))
                .wrap()
        }))
        .children(step.error.map(|(key, error)| error_box(key, error, t)));
    let time = step.time.map(|time| {
        door::on_band(
            words(time, Type::Mono, t.text_tertiary)
                .key(format!("{}.time", step.key))
                .a11y_hidden(),
            Type::Mono,
            Size::Small,
        )
        .h(door::line_height(Type::Body))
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
    .child(mark)
    .child(name)
    .children(time)
}

/// `error` in Mono on a well washed in the error's tone, scrolling past [`ERROR_LINES`].
pub fn error_box(key: impl Into<String>, error: impl Into<String>, t: &Tokens) -> El {
    let error = error.into();
    let said = words(error.clone(), Type::Mono, ink_on_error_tint(t))
        .wrap_anywhere()
        .selectable(true);
    let well = col()
        .key(key.into())
        .role("alert")
        .label(error)
        .w_full()
        .max_h(ERROR_LINES * door::line_height(Type::Mono) + 2.0 * Space::S8.pt())
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(door::inset(col().w_full(), Space::S12, Space::S8).child(said))
        .scroll_bar_styled(crate::scroll_bar(t));
    door::corner(error_tinted(well, t), Radius::Control)
}

const ERROR_TINT: f32 = 0.08;

/// `part` on the ground and in the edge of something that went wrong.
pub(super) fn error_tinted(part: El, t: &Tokens) -> El {
    part.fill(t.error.alpha(ERROR_TINT))
        .border(1.0, t.error.alpha(0.35))
}

/// The error's ink for words on its tint, also where a tinted box lies in a tinted card.
pub(super) fn ink_on_error_tint(t: &Tokens) -> Color {
    [t.bg_tile, t.bg_panel]
        .into_iter()
        .fold(t.error, |ink, ground| {
            let tinted = |ground| mix_srgb(ground, t.error, ERROR_TINT);
            let ground = tinted(tinted(ground));
            moved_until_it_reads(ink, t.text_primary, ground, READS)
        })
}
