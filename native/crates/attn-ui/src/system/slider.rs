use rune::{Drag, El, Live, el, row};

use super::{Radius, disabled, door, focus};
use crate::Tokens;

const TALL: f32 = 14.0;
const THUMB: f32 = 12.0;
const THICK: f32 = 4.0;
const QUIET: f32 = 2.0;

/// How a slider draws its line: with its thumb, thinner without one, or as a line that nothing
/// stands on yet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SliderLook {
    Thumb,
    Quiet,
    #[default]
    Empty,
}

impl SliderLook {
    /// How wide its thumb is, and how thick its line.
    fn sizes(self) -> (f32, f32) {
        match self {
            SliderLook::Thumb => (THUMB, THICK),
            SliderLook::Quiet => (0.0, QUIET),
            SliderLook::Empty => (0.0, THICK),
        }
    }
}

/// Where a slider stands along its line, from 0 to 1. The slider moves with it at the next paint,
/// without a view build.
#[derive(Clone)]
pub struct SliderLine {
    width: f32,
    share: f32,
    look: SliderLook,
    value: Live<f32>,
    gone: Live<[f32; 4]>,
    rest: Live<[f32; 4]>,
    thumb: Live<[f32; 4]>,
}

impl Default for SliderLine {
    fn default() -> SliderLine {
        SliderLine {
            width: 0.0,
            share: 0.0,
            look: SliderLook::default(),
            value: Live::new(0.0),
            gone: Live::new([0.0; 4]),
            rest: Live::new([0.0; 4]),
            thumb: Live::new([0.0; 4]),
        }
    }
}

impl SliderLine {
    pub fn width(&self) -> f32 {
        self.width
    }

    pub fn share(&self) -> f32 {
        self.share
    }

    pub fn lay_out(&mut self, width: f32) {
        self.width = width;
        self.place();
    }

    pub fn stand(&mut self, share: f32, look: SliderLook) {
        self.share = share.clamp(0.0, 1.0);
        self.look = look;
        self.place();
    }

    /// Where along the line the pointer of `drag` is, from 0 to 1.
    pub fn share_at(&self, drag: &Drag) -> f32 {
        let (thumb, _) = self.look.sizes();
        ((drag.x - thumb / 2.0) / (drag.w - thumb).max(1.0)).clamp(0.0, 1.0)
    }

    fn place(&self) {
        let (thumb, thick) = self.look.sizes();
        let across = (self.width - thumb).max(0.0);
        let (gone, top) = (across * self.share, (TALL - thick) / 2.0);
        self.value.set(self.share);
        self.gone.set([0.0, top, gone, thick]);
        self.rest.set([gone + thumb, top, across - gone, thick]);
        self.thumb.set([gone, (TALL - THUMB) / 2.0, thumb, THUMB]);
    }
}

/// A line that a thumb slides along, as `line` stands, as wide as its row has room. Whoever draws it
/// tells `line` its width and what the person does to it.
pub fn slider(
    key: impl Into<String>,
    label: impl Into<String>,
    line: &SliderLine,
    is_disabled: bool,
    t: &Tokens,
) -> El {
    let key = key.into();
    let gone = format!("{key}.gone");
    let slider = row()
        .key(key)
        .role("slider")
        .label(label.into())
        .live_range_value(&line.value)
        .grow(1.0)
        .min_w(0.0)
        .h(TALL)
        .max_h(TALL);
    let part = |rect: &Live<[f32; 4]>| el().absolute(0.0, 0.0).size(0.0, 0.0).live_rect(rect);
    let slider = slider
        .child(part(&line.gone).key(gone).fill(t.accent))
        .child(part(&line.rest).fill(t.border))
        .child(door::corner(part(&line.thumb), Radius::Round).fill(t.text_primary));
    match is_disabled {
        true => disabled::dim(slider).disabled(true),
        false => focus::ring(slider, t),
    }
}
