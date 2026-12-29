use rune::{Color, El, el};

use crate::Tokens;
use crate::colors::rgb;
use crate::system::{Radius, Type, rounded, words};

/// The grounds a [`monogram`] takes, one per name.
const GROUNDS: [[u8; 3]; 6] = [
    [0x72, 0xa7, 0xf0],
    [0xe6, 0xa9, 0x5e],
    [0x7a, 0xc4, 0x8a],
    [0xc4, 0x85, 0xe6],
    [0xe6, 0x85, 0x85],
    [0x6e, 0xc6, 0xc6],
];

const INK: [u8; 3] = [0x0e, 0x0e, 0x10];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MonogramSize {
    /// 18: at the start of a row or a field.
    Small,
    /// 26: in a tile's header.
    Regular,
    /// 44: over a page about the one it names.
    Large,
}

impl MonogramSize {
    pub fn named(size: &str) -> Option<MonogramSize> {
        Some(match size {
            "small" => MonogramSize::Small,
            "regular" => MonogramSize::Regular,
            "large" => MonogramSize::Large,
            _ => return None,
        })
    }

    pub const fn side(self) -> f32 {
        match self {
            MonogramSize::Small => 18.0,
            MonogramSize::Regular => 26.0,
            MonogramSize::Large => 44.0,
        }
    }
}

fn ground(name: &str) -> Color {
    let mut hash: u32 = 0;
    for byte in name.trim().to_ascii_lowercase().bytes() {
        hash = (hash.wrapping_mul(31).wrapping_add(u32::from(byte))) % 1_000_003;
    }
    rgb(GROUNDS[(hash as usize) % GROUNDS.len()])
}

/// The first letter of `name` on a colour that is always the same for that name, or a quiet
/// `+` while the name is empty. It says nothing to a screen reader: the name stands beside it.
pub fn monogram(name: &str, size: MonogramSize, t: &Tokens) -> El {
    let side = size.side();
    let (radius, kind) = match size {
        MonogramSize::Small => (Radius::Control, Type::Control),
        MonogramSize::Regular => (Radius::Card, Type::Name),
        MonogramSize::Large => (Radius::Panel, Type::PageTitle),
    };
    let (initial, fill, ink) = match name.trim().chars().next() {
        Some(first) => (first.to_uppercase().collect(), ground(name), rgb(INK)),
        None => ("+".to_owned(), t.bg_elevated, t.text_muted),
    };
    rounded(
        el().w(side)
            .h(side)
            .min_w(side)
            .min_h(side)
            .fill(fill)
            .center()
            .a11y_hidden()
            .child(words(initial, kind, ink).single_line()),
        radius,
    )
}
