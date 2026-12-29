use rune::{Beat, Color, Easing, El, Sequence, el};

use super::{Radius, door};
use crate::Tokens;
use crate::colors::mix_srgb;

/// One round of a dot, in seconds.
const ROUND: f64 = 1.15;
/// How long after the dot before it each dot starts.
const LATER: f64 = 0.14;
const FPS: f32 = 30.0;
const EASE: Easing = Easing::cubic(0.4, 0.0, 0.35, 1.0);

/// Where the busy dots stand, which sets how large they are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BusyDots {
    /// 4, white in a grey pill: over the corner of a bot's picture.
    Pill,
    /// 3, in a smaller pill: over the corner of the picture in a tile's header.
    SmallPill,
    /// 2.3, in the smallest pill: over the corner of the picture before a name.
    TinyPill,
    /// 4.5: before the words that say what is busy.
    Small,
    /// 8: where a reply will come.
    Large,
}

/// A round of a dot that hops `high` points over its place: up and bright, then down and dim, then
/// a rest.
const fn hop(high: f32) -> [Beat; 4] {
    let low = Beat::new(0.0).opacity(0.42).translate(0.0, high * 0.35);
    [
        low,
        Beat {
            at: ROUND * 0.26,
            ..Beat::new(0.0).translate(0.0, -high).easing(EASE)
        },
        Beat {
            at: ROUND * 0.56,
            ..low.easing(EASE)
        },
        Beat { at: ROUND, ..low },
    ]
}

impl BusyDots {
    /// How wide and how high the pills are.
    pub(crate) const PILL: (f32, f32) = (27.0, 16.0);
    pub(crate) const SMALL_PILL: (f32, f32) = (21.0, 12.0);
    pub(crate) const TINY_PILL: (f32, f32) = (15.0, 9.0);

    pub fn named(size: &str) -> Option<BusyDots> {
        Some(match size {
            "small" => BusyDots::Small,
            "large" => BusyDots::Large,
            _ => return None,
        })
    }

    /// How wide a dot is, the gap between two, and one dot's round.
    fn shape(self) -> (f32, f32, &'static [Beat]) {
        match self {
            BusyDots::Pill => (4.0, 2.5, const { &hop(2.5) }),
            BusyDots::SmallPill => (3.0, 2.0, const { &hop(2.0) }),
            BusyDots::TinyPill => (2.3, 1.4, const { &hop(1.4) }),
            BusyDots::Small => (4.5, 3.0, const { &hop(3.0) }),
            BusyDots::Large => (8.0, 5.0, const { &hop(5.0) }),
        }
    }

    fn drawn(self, ink: Color) -> El {
        let (side, gap, round) = self.shape();
        let dot = |n: usize| {
            door::corner(el().size(side, side), Radius::Round)
                .absolute(n as f32 * (side + gap), 0.0)
                .fill(ink)
                .sequence(
                    Sequence::new(round)
                        .delay(n as f64 * LATER)
                        .repeating()
                        .fps(FPS),
                )
        };
        el().size(3.0 * side + 2.0 * gap, side)
            .children((0..3).map(dot))
    }

    /// Three dots that hop one after another: the sign that a bot or a worker is busy. Under reduced
    /// motion they stand still. A screen reader says `label`, and skips the dots without one.
    pub fn build(self, label: Option<String>, t: &Tokens) -> El {
        let in_pill = |(wide, high)| {
            let (depth, ink) = match t.dark {
                true => (0.22, t.text_primary),
                false => (0.7, t.bg_panel),
            };
            door::corner(el().size(wide, high), Radius::Round)
                .center()
                .fill(mix_srgb(t.bg_panel, t.text_primary, depth))
                .child(self.drawn(ink))
        };
        let mark = match self {
            BusyDots::Pill => in_pill(Self::PILL),
            BusyDots::SmallPill => in_pill(Self::SMALL_PILL),
            BusyDots::TinyPill => in_pill(Self::TINY_PILL),
            BusyDots::Small | BusyDots::Large => self.drawn(t.text_secondary),
        };
        match label {
            Some(label) => mark.role("img").label(label),
            None => mark.a11y_hidden(),
        }
    }
}
