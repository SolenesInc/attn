use rune::{El, ScrollSpec, col, el, row};
use rune_kit::ScrollBar;

use super::checklist::{Checklist, error_box};
use super::prose::Prose;
use super::surface::Surface;
use crate::Tokens;
use crate::system::{Said, Space, Type, door, words};

/// The card's widest, inset included: a failed start's four buttons in one row with room
/// between Open terminal and Close.
const MEASURE: f32 = 560.0;
/// How far down a tall tile the card stands at most, so it reads as the tile's own.
const DROP: f32 = 160.0;

/// A start that has not shown its terminal yet, or a run that failed, on one card: what it is and
/// where, its steps or its error, and once it failed, the buttons that deal with it under them.
pub struct LaunchCard {
    key: String,
    title: Said,
    place: Option<String>,
    says: Option<String>,
    steps: Option<Checklist>,
    error: Option<(String, String)>,
    actions: Vec<El>,
    close: Option<El>,
    note: Option<Prose>,
}

impl LaunchCard {
    /// The card keyed `{key}.card`, under `title`, keyed `{key}.title`.
    pub fn new(key: impl Into<String>, title: impl Into<Said>) -> LaunchCard {
        LaunchCard {
            key: key.into(),
            title: title.into(),
            place: None,
            says: None,
            steps: None,
            error: None,
            actions: Vec::new(),
            close: None,
            note: None,
        }
    }

    /// Where it starts, such as a folder, read exactly as given.
    pub fn place(mut self, place: impl Into<String>) -> Self {
        self.place = Some(place.into());
        self
    }

    /// What went wrong, as one sentence under the title, keyed `{key}.says`.
    pub fn says(mut self, sentence: impl Into<String>) -> Self {
        self.says = Some(sentence.into());
        self
    }

    pub fn steps(mut self, steps: Checklist) -> Self {
        self.steps = Some(steps);
        self
    }

    /// Why it failed when no step of it did, in a well keyed `key`, read exactly as given.
    pub fn error(mut self, key: impl Into<String>, error: impl Into<String>) -> Self {
        self.error = Some((key.into(), error.into()));
        self
    }

    /// A button that deals with the failure, after those before it: the first is the main one.
    pub fn action(mut self, button: impl Into<El>) -> Self {
        self.actions.push(button.into());
        self
    }

    /// The button that gives the start up, at the end of the buttons' row.
    pub fn close(mut self, button: impl Into<El>) -> Self {
        self.close = Some(button.into());
        self
    }

    /// What closing does, under the buttons.
    pub fn note(mut self, note: Prose) -> Self {
        self.note = Some(note);
        self
    }

    /// The card alone, as wide as its place up to its measure.
    pub fn card(self, t: &Tokens) -> El {
        let head = door::gap(col().w_full(), Space::S2)
            .child(
                words(self.title, Type::Heading, t.text_primary)
                    .key(format!("{}.title", self.key))
                    .wrap(),
            )
            .children(
                self.place
                    .map(|place| words(place, Type::Small, t.text_tertiary).wrap_anywhere()),
            )
            .children(self.says.map(|sentence| {
                words(sentence, Type::Body, t.text_secondary)
                    .key(format!("{}.says", self.key))
                    .wrap()
            }));
        let steps = self
            .steps
            .map(|steps| door::ruled_above(steps.build(t).el, Space::S16, t.border_subtle));
        let error = self.error.map(|(key, error)| {
            door::ruled_above(
                col().w_full().child(error_box(key, error, t)),
                Space::S16,
                t.border_subtle,
            )
        });
        let foot = (!self.actions.is_empty() || self.close.is_some()).then(|| {
            let buttons = door::gaps(
                row().w_full().flex_wrap().items_center(),
                Space::S8,
                Space::S8,
            )
            .children(self.actions)
            .child(el().grow(1.0))
            .children(self.close);
            let foot = door::gap(col().w_full(), Space::S8)
                .child(buttons)
                .children(self.note.map(|note| note.el(t)));
            door::ruled_above(foot, Space::S16, t.border_subtle)
        });
        let body = door::gap(col().w_full(), Space::S16)
            .child(head)
            .children(steps)
            .children(error)
            .children(foot);
        Surface::card(
            door::inset(col().w_full(), Space::S24, Space::S24).child(body),
            t,
        )
        .key(format!("{}.card", self.key))
        .max_w(MEASURE)
    }

    /// The card high in a tile of its own, which scrolls when the card is taller.
    pub fn build(self, t: &Tokens) -> El {
        LaunchCard::placed(self.card(t), t)
    }

    /// Where [`LaunchCard::build`] stands a card made with [`LaunchCard::card`].
    pub fn placed(card: El, t: &Tokens) -> El {
        let placed = col()
            .w_full()
            .shrink()
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(door::sides(
                col()
                    .w_full()
                    .max_w(MEASURE + 2.0 * Space::S16.pt())
                    .self_center()
                    .child(card),
                Space::S16,
                Space::S16,
            ))
            .scroll_bar_styled(crate::scroll_bar(t));
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(el().grow(1.0).max_h(DROP))
            .child(placed)
            .child(el().grow(3.0))
    }
}
