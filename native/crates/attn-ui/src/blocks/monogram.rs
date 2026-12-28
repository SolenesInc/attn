use rune::{Color, Cycle, El, LoopSpec, Shadow, el};

use crate::Tokens;
use crate::colors::rgb;
use crate::system::{BusyDots, Radius, Type, door, hover_layer, rounded, words};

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
    Header,
    /// 36: over two lines, as in a bot's row.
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

    pub fn side(self) -> f32 {
        self.shape().0
    }

    /// How large the picture is, how round its corners are and how its letter is set.
    fn shape(self) -> (f32, Radius, Type) {
        match self {
            MonogramSize::Small => (18.0, Radius::Control, Type::Control),
            MonogramSize::Header => (26.0, Radius::Card, Type::Name),
            MonogramSize::Regular => (36.0, Radius::Card, Type::PageTitle),
            MonogramSize::Large => (44.0, Radius::Panel, Type::PageTitle),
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
    let (side, radius, kind) = size.shape();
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

/// What a bot's picture shows of the bot at work.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AtWork {
    /// The bot itself is busy: the busy dots over the lower right corner.
    pub busy: bool,
    /// A worker or a routine runs for it: a light in the picture's colour breathes around it.
    pub running: bool,
}

/// How far the busy dots' pill reaches past the picture's right side and below it.
const REACH: (f32, f32) = (9.0, 8.0);
/// The gap round the pill, in the colour the picture lies on.
const GAP: f32 = 2.5;

/// [`monogram`] with what `at_work` says. `ground` is what it lies on.
pub fn monogram_at_work(
    name: &str,
    size: MonogramSize,
    at_work: AtWork,
    ground: Color,
    t: &Tokens,
) -> El {
    if at_work == AtWork::default() {
        return monogram(name, size, t);
    }
    let (wide, high) = BusyDots::PILL;
    let gap = |fill: Color| {
        rounded(
            el().size(wide + 2.0 * GAP, high + 2.0 * GAP).fill(fill),
            Radius::Round,
        )
        .pin(None, None, Some(-REACH.0 - GAP), Some(-REACH.1 - GAP))
    };
    let (side, _, _) = size.shape();
    let mut picture = el().size(side, side).min_w(side).min_h(side);
    if at_work.running {
        picture = picture.child(glow(name, size, t));
    }
    picture = picture.child(monogram(name, size, t));
    if at_work.busy {
        let pill = BusyDots::Pill.build(None, t);
        picture = picture
            .child(gap(ground))
            .child(gap(hover_layer(ground, t)).group_opacity(0.0, 1.0))
            .child(pill.pin(None, None, Some(-REACH.0), Some(-REACH.1)));
    }
    picture
}

/// One breath of the glow, in seconds.
const BREATH: f32 = 2.8;
/// Half the rate of the dots, as a glow can stand for hours.
const BREATH_FPS: f32 = 15.0;
/// How strong the glow is at its weakest, and for people who asked for less motion.
const FAINT: f32 = 0.1;
const STILL: f32 = 0.55;
static BREATH_IN_DARK: [(f32, f32); 17] = breath(0.85);
static BREATH_IN_LIGHT: [(f32, f32); 17] = breath(0.55);

/// From faint to `strongest` and back, evenly in and out.
const fn breath(strongest: f32) -> [(f32, f32); 17] {
    let mut stops = [(0.0, 0.0); 17];
    let mut n = 0;
    while n < stops.len() {
        let at = n as f32 / 16.0;
        let along = if at <= 0.5 { 2.0 * at } else { 2.0 - 2.0 * at };
        let eased = along * along * (3.0 - 2.0 * along);
        stops[n] = (at, FAINT + (strongest - FAINT) * eased);
        n += 1;
    }
    stops
}

/// The light around the picture of `name`. Every glow breathes with the wall clock, so all of
/// them breathe together.
fn glow(name: &str, size: MonogramSize, t: &Tokens) -> El {
    let (side, radius, _) = size.shape();
    let stops = match t.dark {
        true => &BREATH_IN_DARK,
        false => &BREATH_IN_LIGHT,
    };
    door::corner(el().pin(Some(1.0), Some(1.0), Some(1.0), Some(1.0)), radius)
        .box_shadow(Shadow {
            blur: 0.34 * side,
            spread: 0.09 * side,
            color: ground(name),
            ..Shadow::default()
        })
        .looping(LoopSpec::cycle(Cycle {
            period: BREATH,
            phase: 0.0,
            stops,
            still: STILL,
            fps: BREATH_FPS,
        }))
}
