use rune::{El, col, row};

use super::actions::Actions;
use super::block::{Block, Kind, Opens, Room, bounded, scrolling, spaced};
use super::measure::OVER_TILE;
use crate::system::{Said, Size, Space, Type, door, words};
use crate::{Frame, Tokens};

/// A small form opened from a control and anchored beside it: its title, controls beside the
/// title, a body of blocks and a line of actions, on a panel. Whoever opens it anchors it and
/// says what closes it.
pub struct Popover {
    key: String,
    title: Said,
    aside: Vec<El>,
    about: Option<Block>,
    body: Vec<Block>,
    actions: Option<Actions>,
    focusable: bool,
    reading: bool,
    sectioned: bool,
    holding: bool,
}

/// A popover's width: its harness segments and its effort segments keep one line each, and a
/// model's name with its mark, "Opus 5.5 · recommended" at 157.8 in `Name`, keeps one.
const WIDTH: f32 = 280.0;

impl Popover {
    /// `key` names the popover, which reads as a dialog named `title`; its title is
    /// `{key}.heading`.
    pub fn new(key: impl Into<String>, title: impl Into<Said>) -> Popover {
        Popover {
            key: key.into(),
            title: title.into(),
            aside: Vec::new(),
            about: None,
            body: Vec::new(),
            actions: None,
            focusable: true,
            reading: false,
            sectioned: false,
            holding: false,
        }
    }

    /// A control beside the title, such as the one that closes the popover.
    pub fn aside(mut self, control: impl Into<El>) -> Self {
        self.aside.push(control.into());
        self
    }

    /// What the popover is about, such as the passage a comment is on: under the title, it
    /// stays in view while the body scrolls to the field being written in.
    pub fn about(mut self, block: Block) -> Self {
        self.about = Some(block);
        self
    }

    /// As wide as a document's line, for a popover whose body is writing, such as a comment
    /// and the review it goes with. It never runs past the room its container gives it.
    pub fn reading(mut self) -> Self {
        self.reading = true;
        self
    }

    pub fn push(mut self, block: Block) -> Self {
        self.body.push(block);
        self
    }

    pub fn push_all(mut self, blocks: impl IntoIterator<Item = Block>) -> Self {
        self.body.extend(blocks);
        self
    }

    /// A popover that only shows, such as a preview under the pointer: it takes no focus of
    /// its own, so the keyboard reaches only its controls.
    pub fn shown_only(mut self) -> Self {
        self.focusable = false;
        self
    }

    /// A popover whose content names it: its title is read and not drawn, and rules part what it
    /// is about, its body and its actions.
    pub fn sectioned(mut self) -> Self {
        self.sectioned = true;
        self
    }

    /// The popover holds the keyboard: its edge takes the accent.
    pub fn holding(mut self, holding: bool) -> Self {
        self.holding = holding;
        self
    }

    pub fn actions(mut self, actions: Actions) -> Self {
        self.actions = Some(actions);
        self
    }

    pub fn build(self, t: &Tokens) -> El {
        let title = words(self.title.clone(), Type::Name, t.text_primary)
            .key(format!("{}.heading", self.key))
            .role("heading")
            .wrap();
        let banded = !self.aside.is_empty();
        let title = if banded {
            door::on_band(title, Type::Name, Size::Compact)
        } else {
            title
        };
        let beside = door::gap(row().items_center(), Space::S8).children(self.aside);
        let beside = if banded {
            beside.h(Size::Compact.height())
        } else {
            beside
        };
        let head = door::gap(row().w_full().items_start(), Space::S12)
            .child(col().grow(1.0).min_w(0.0).child(title))
            .child(beside);
        let about = self.about.map(|about| spaced(vec![about], gap, None));
        let parted = !self.body.is_empty();
        let head = if self.sectioned {
            about.map(|about| {
                let about = if parted {
                    door::rows(about, Space::S0, Space::S12)
                        .border_sides([0.0, 0.0, 1.0, 0.0], t.border)
                } else {
                    about
                };
                door::inset(col().w_full().child(about), INSET, Space::S0)
            })
        } else {
            let head = door::gap(col().w_full(), Space::S4)
                .child(head)
                .children(about);
            Some(door::inset(head, INSET, Space::S0))
        };
        let actions = self.actions.map(|actions| {
            let line = actions.build().el.key(format!("{}.actions", self.key));
            let line = if self.sectioned {
                let line = door::rows(line, Space::S12, Space::S0)
                    .border_sides([1.0, 0.0, 0.0, 0.0], t.border);
                col().w_full().child(line)
            } else {
                line
            };
            door::inset(line, INSET, Space::S0)
        });
        let body = (!self.body.is_empty()).then(|| {
            let content =
                door::ring_ends(door::inset(spaced(self.body, gap, None), INSET, Space::S0));
            scrolling(
                door::over_ring_room(col())
                    .key(format!("{}.body", self.key))
                    .child(content),
                Opens::AtStart,
                t,
            )
        });
        let surface = door::gap(bounded(head, body, actions, Room::Fit), Space::S12)
            .key(self.key)
            .role("dialog")
            .label(self.title.text())
            .focusable(self.focusable)
            .tab_index(-1)
            .no_focus_ring();
        let frame = match self.holding {
            true => Frame::panel(t).edged(t.accent),
            false => Frame::panel(t),
        };
        let panel = frame.draw_clipped(door::inset(surface, Space::S0, INSET));
        let panel = if self.reading {
            panel.max_w(OVER_TILE)
        } else {
            panel.w(WIDTH)
        };
        panel.min_h(0.0)
    }
}

/// The room between a popover's sides and what it holds. Its body scrolls with that room, and
/// the focus ring's reach above and below, inside it, so its scroll bar stands beside the words
/// and a control's ring stays whole at either end of the scroll.
const INSET: Space = Space::S12;

/// A popover is small and close to what opened it: its blocks stand one step apart, closer
/// than a page's or a form's.
fn gap(_: Kind, _: Kind) -> Space {
    Space::S12
}
