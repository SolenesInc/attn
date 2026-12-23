use rune::{El, col, row};

use super::block::{Block, Kind, inner_gap, spaced};
use super::measure::COPY_FLOOR;
use crate::Tokens;
use crate::system::{Radius, Said, Size, Space, Type, door, words};

/// One setting on a raised card: its name and what it does on the left, its control on the
/// right. Where the words would get narrower than they read, the control moves under them, and
/// the words then wrap to the card however narrow it is.
pub struct SettingRow {
    key: String,
    title: Said,
    copy: Said,
    note: Option<El>,
    control: El,
    nested: Vec<Block>,
    recessed: bool,
}

impl SettingRow {
    /// One setting keyed `key`.
    pub fn new(
        key: impl Into<String>,
        title: impl Into<Said>,
        copy: impl Into<Said>,
        control: impl Into<El>,
    ) -> Self {
        SettingRow {
            key: key.into(),
            title: title.into(),
            copy: copy.into(),
            note: None,
            control: control.into(),
            nested: Vec::new(),
            recessed: false,
        }
    }

    /// Small print under the copy, such as what else the setting does or a shortcut.
    pub fn note(mut self, note: Option<El>) -> Self {
        self.note = note;
        self
    }

    /// A block inside the card, under the setting and set in from its start, such as a
    /// setting that needs this one.
    pub fn nest(mut self, block: Block) -> Self {
        self.nested.push(block);
        self
    }

    /// The card is drawn on the page's ground, for a card nested in another.
    pub fn recessed(mut self) -> Self {
        self.recessed = true;
        self
    }

    pub fn build(self, t: &Tokens) -> Block {
        let name = self.title.text();
        let said = door::gap(col().grow(1.0).flex_basis(COPY_FLOOR).min_w(0.0), Space::S4)
            .child(words(self.title, Type::Name, t.text_primary).wrap())
            .children(
                (!self.copy.is_empty())
                    .then(|| words(self.copy, Type::Small, t.text_secondary).wrap()),
            )
            .children(self.note);
        let line = door::gaps(
            row()
                .flex_wrap()
                .w_full()
                .min_h(Size::Regular.height())
                .items_center()
                .child(said)
                .child(self.control),
            Space::S12,
            Space::S16,
        );
        let card = match self.nested.is_empty() {
            true => line,
            false => door::gap(col().w_full(), Space::S16)
                .child(line)
                .child(door::sides(
                    spaced(self.nested, inner_gap, None),
                    Space::S24,
                    Space::S0,
                )),
        };
        let fill = if self.recessed {
            t.bg_panel
        } else {
            t.bg_elevated
        };
        let card = door::inset(
            card.fill(fill)
                .border(1.0, t.border_subtle)
                .key(self.key)
                .role("group")
                .label(name),
            Space::S16,
            Space::S12,
        );
        Block::new(Kind::SettingRow, door::corner(card, Radius::Card))
    }
}
