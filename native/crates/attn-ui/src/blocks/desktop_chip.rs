use rune::El;

use super::Inline;
use crate::Tokens;
use crate::system::{self, GroupHead, ListRow, Size, Type, words};

/// What a desktop's chip or heading shows while the person drags a tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DesktopMark {
    /// The tile comes from it.
    Source,
    /// The tile could land on it.
    Accepts,
    /// The tile lands on it if let go now.
    Target,
}

/// A desktop as its number in a list's strip of chips.
pub struct DesktopChip<'a> {
    pub key: String,
    pub name: &'a str,
    pub slot: i64,
    /// The desktop is the current one, which keeps its chip lit while Home shows.
    pub current: bool,
    /// Home shows over the desktops, so no desktop is the one in view.
    pub home: bool,
    /// The desktop holds no tile.
    pub empty: bool,
    pub waiting: bool,
    pub asks: bool,
    pub keys: Option<&'a str>,
    pub drop: Option<DesktopMark>,
}

impl DesktopChip<'_> {
    /// The chip, whose press is the caller's.
    pub fn build(self, t: &Tokens) -> El {
        let named = desktop_named(self.name, self.keys);
        let label = format!(
            "{named}{}{}",
            waiting_words(self.waiting),
            if self.asks { ", has open asks" } else { "" }
        );
        let face = system::number_chip(self.slot, self.current, self.empty, t)
            .children(self.waiting.then(|| waiting_dot(t)));
        let chip = system::chip_button(self.key, label, face, false, Size::Small, t)
            .help(named)
            .a11y_value(desktop_value(self.current && !self.home, self.empty));
        desktop_marked(chip, self.drop, t)
    }
}

/// The desktops a strip has no chip of their own for, as their count.
pub struct MoreDesktops {
    pub key: String,
    pub count: usize,
    /// The current desktop is one of them.
    pub current: bool,
    pub waiting: bool,
    /// They are left out for want of room, and not for want of a shortcut.
    pub crowded: bool,
}

impl MoreDesktops {
    /// The chip, whose press is the caller's.
    pub fn build(self, t: &Tokens) -> El {
        let ink = match self.current {
            true => t.text_primary,
            false => t.text_tertiary,
        };
        let face = system::tonal_chip(words(format!("+{}", self.count), Type::Tag, ink), t)
            .children(self.waiting.then(|| waiting_dot(t)));
        let label = format!(
            "{}{}",
            more_desktops(self.count, self.crowded),
            waiting_words(self.waiting)
        );
        system::chip_button(self.key, label, face, false, Size::Small, t)
    }
}

/// A list's last line: `chips` read together as `label`, over the heading of the current one.
pub fn chip_strip(
    key: impl Into<String>,
    chips_key: impl Into<String>,
    label: impl Into<String>,
    chips: Vec<El>,
    head: GroupHead,
    t: &Tokens,
) -> El {
    ListRow::column()
        .key(key.into())
        .border_sides([1.0, 0.0, 0.0, 0.0], t.border)
        .children((!chips.is_empty()).then(|| {
            Inline::tight()
                .key(chips_key.into())
                .role("group")
                .label(label.into())
                .w_full()
                .children(chips)
        }))
        .child(head.heading().build(t))
}

/// What a desktop's chip is called, with the `keys` that go to it.
pub fn desktop_named(name: &str, keys: Option<&str>) -> String {
    match keys {
        Some(keys) => format!("{name} ({keys})"),
        None => name.to_owned(),
    }
}

/// What a desktop's chip reads as its value.
pub fn desktop_value(current: bool, empty: bool) -> &'static str {
    match (current, empty) {
        (true, true) => "current, Empty desktop",
        (true, false) => "current",
        (false, true) => "Empty desktop",
        (false, false) => "",
    }
}

/// How the chip that counts desktops says them.
pub fn more_desktops(count: usize, crowded: bool) -> String {
    format!(
        "{count} more desktop{}{}",
        if count == 1 { "" } else { "s" },
        if crowded { "" } else { " without a shortcut" }
    )
}

/// `chip` with the `mark` of a tile being dragged.
pub fn desktop_marked(chip: El, mark: Option<DesktopMark>, t: &Tokens) -> El {
    match mark {
        None => chip,
        Some(DesktopMark::Source) => chip.opacity(0.4),
        Some(DesktopMark::Accepts) => chip.border(1.0, t.brand).border_dash(2.0, 2.0),
        Some(DesktopMark::Target) => chip.border(1.0, t.brand).fill(t.brand.alpha(0.18)),
    }
}

fn waiting_words(waiting: bool) -> &'static str {
    match waiting {
        true => ", has turns waiting",
        false => "",
    }
}

/// How far a desktop chip's waiting dot hangs past its corner: half the dot.
const DOT_OVERHANG: f32 = system::RINGED_DOT / 2.0;

/// The dot on the corner of a chip where turns wait.
pub fn waiting_dot(t: &Tokens) -> El {
    system::ringed_dot(t.warning, t.bg_panel).pin(
        None,
        Some(-DOT_OVERHANG),
        Some(-DOT_OVERHANG),
        None,
    )
}
