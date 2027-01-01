use rune::{Align, Beat, Color, Easing, El, Sequence, Side, el, row};

use crate::colors::{MARK_READS, READS, mix_srgb, moved_until_it_reads};
use crate::system::{IconSize, Radius, Space, Type, door, glyph, words};
use crate::{Frame, Tokens, glyph as marks};

/// The short answer to a copy, lifted off the words that were pressed: what was copied, or that
/// nothing was. It is drawn over the window in its own layer and takes no pointer, so neither the
/// words nor anything around them move.
pub struct Lift {
    said: String,
    done: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiftStep {
    Rising,
    Leaving,
    Still,
}

/// The agreed motion of a copied id, from the prototype on seed s-8123q4.
const RISE: f64 = 0.345;
const HALO: f64 = 0.55;
const CHECK: (f64, f64) = (0.07, 0.275);

const RISING: &[Beat] = &[
    Beat::new(0.0).opacity(0.0).scale(0.93).translate(0.0, 12.0),
    Beat::new(RISE * 0.63)
        .translate(0.0, -2.0)
        .easing(Easing::cubic(0.16, 0.76, 0.25, 1.0)),
    Beat::new(RISE).easing(Easing::cubic(0.16, 0.76, 0.25, 1.0)),
];
const LEAVING: &[Beat] = &[
    Beat::new(0.0),
    Beat::new(Lift::LEAVES)
        .opacity(0.0)
        .easing(Easing::EASE_OUT),
];
const CHECKING: &[Beat] = &[
    Beat::new(0.0).opacity(0.0).scale(0.6),
    Beat::new(CHECK.0).opacity(0.0).scale(0.6),
    Beat::new(CHECK.1).easing(Easing::EASE_OUT),
];
const FADING: &[Beat] = &[
    Beat::new(0.0),
    Beat::new(HALO).opacity(0.0).easing(Easing::EASE_OUT),
];

const GAP: f32 = 6.0;
const HALO_ROOM: (f32, f32) = (3.0, 2.0);
const HALO_LINE: f32 = 1.5;
const TALL: f32 = 26.0;

impl Lift {
    /// How long it takes to go.
    pub const LEAVES: f64 = 0.12;

    pub fn done(said: impl Into<String>) -> Lift {
        Lift {
            said: said.into(),
            done: true,
        }
    }

    pub fn failed(said: impl Into<String>) -> Lift {
        Lift {
            said: said.into(),
            done: false,
        }
    }

    fn tone(&self, t: &Tokens) -> Color {
        if self.done { t.success } else { t.error }
    }

    /// The layers over `words`, the box of the pressed words in the window. `key` names this one
    /// showing, so the next one starts from its first beat.
    pub fn over(self, words: [f32; 4], key: &str, step: LiftStep, t: &Tokens) -> Vec<El> {
        let halo = (step == LiftStep::Rising && self.done).then(|| halo(words, key, t));
        let raised = self.raised(key, step, t);
        let over = el().key(key.to_owned()).child(raised).anchored_rect(
            words,
            Side::Top,
            Align::Center,
            GAP,
        );
        halo.into_iter()
            .chain([over])
            .map(|layer| layer.inert().a11y_hidden().modal_exempt(true))
            .collect()
    }

    fn raised(self, key: &str, step: LiftStep, t: &Tokens) -> El {
        let tone = self.tone(t);
        let ground = mix_srgb(t.bg_panel, tone, if t.dark { 0.18 } else { 0.16 });
        let ink = moved_until_it_reads(tone, t.text_primary, ground, READS);
        let edge = moved_until_it_reads(tone.alpha(1.0), t.text_primary, ground, MARK_READS);
        let mark = if self.done {
            marks::CHECK
        } else {
            marks::TIMES
        };
        let mark = glyph(mark, IconSize::Small, ink).key(format!("{key}.mark"));
        let mark = match step {
            LiftStep::Rising if self.done => mark.sequence(Sequence::new(CHECKING)),
            _ => mark,
        };
        let said = words(self.said, Type::Control, ink).single_line();
        let lifted = door::gap(row().items_center(), Space::S4)
            .child(mark)
            .child(said)
            .h(TALL)
            .fill(ground)
            .border(1.0, mix_srgb(ground, edge, 0.6))
            .box_shadow(Frame::menu(t).shadow());
        let lifted = door::corner(door::inset(lifted, Space::S8, Space::S0), Radius::Card);
        match step {
            LiftStep::Rising => lifted
                .key(format!("{key}.rising"))
                .sequence(Sequence::new(RISING)),
            LiftStep::Leaving => lifted
                .key(format!("{key}.leaving"))
                .sequence(Sequence::new(LEAVING)),
            LiftStep::Still => lifted.key(format!("{key}.still")),
        }
    }
}

fn halo([x, y, w, h]: [f32; 4], key: &str, t: &Tokens) -> El {
    let (across, down) = HALO_ROOM;
    let halo = el()
        .key(format!("{key}.halo"))
        .absolute(x - across, y - down)
        .w(w + 2.0 * across)
        .h(h + 2.0 * down)
        .border(HALO_LINE, t.success)
        .sequence(Sequence::new(FADING));
    door::corner(halo, Radius::Control)
}
