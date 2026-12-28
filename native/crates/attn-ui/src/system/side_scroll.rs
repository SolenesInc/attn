use rune::{Drag, El, Live, Phase, Tx, WheelEvent, el};

use super::{Radius, door};
use crate::Tokens;

const TRACK: f32 = 8.0;
const THUMB: f32 = 6.0;
const SHORTEST_THUMB: f32 = 24.0;

/// Where a box stands whose content is wider than the box. The content and the bar follow it at
/// the next paint, without a view build. A clone is the same box.
#[derive(Clone, Debug)]
pub struct SideScroll {
    widths: Live<[f32; 2]>,
    shift: Live<[f32; 2]>,
    thumb: Live<[f32; 4]>,
}

impl Default for SideScroll {
    fn default() -> SideScroll {
        SideScroll {
            widths: Live::new([0.0; 2]),
            shift: Live::new([0.0; 2]),
            thumb: Live::new([0.0; 4]),
        }
    }
}

impl SideScroll {
    pub fn fit(&self, room: f32, content: f32) {
        self.widths.set([room, content]);
        self.go_to(self.at());
    }

    pub fn at(&self) -> f32 {
        0.0 - self.shift.get()[0]
    }

    pub fn room(&self) -> f32 {
        self.widths.get()[0]
    }

    pub fn overflows(&self) -> bool {
        self.furthest() > 0.5
    }

    pub fn go_to(&self, at: f32) {
        let at = at.clamp(0.0, self.furthest());
        self.shift.set([0.0 - at, 0.0]);
        let long = self.thumb_long();
        let x = match self.overflows() {
            true => at / self.furthest() * (self.room() - long),
            false => 0.0,
        };
        self.thumb.set([x, (TRACK - THUMB) / 2.0, long, THUMB]);
    }

    /// Moves the content as little as shows `from..to` of it with `beside` around that.
    pub fn show(&self, from: f32, to: f32, beside: f32) {
        let (at, room) = (self.at(), self.room());
        if from - beside < at {
            self.go_to(from - beside);
        } else if to + beside > at + room {
            self.go_to(to + beside - room);
        }
    }

    /// Takes a sideways turn of the wheel, and leaves any other to what the box stands in.
    pub fn wheel(&self, turned: &WheelEvent) -> bool {
        if !self.overflows() || turned.dx.abs() <= turned.dy.abs() {
            return false;
        }
        self.go_to(self.at() - turned.dx);
        true
    }

    fn furthest(&self) -> f32 {
        let [room, content] = self.widths.get();
        (content - room).max(0.0)
    }

    fn thumb_long(&self) -> f32 {
        let [room, content] = self.widths.get();
        (room * room / content.max(1.0))
            .max(SHORTEST_THUMB)
            .min(room)
    }

    fn drag_thumb(&self, drag: &mut Drag) {
        let [x, _, long, _] = self.thumb.get();
        if drag.phase == Phase::Down {
            let on_thumb = x <= drag.x && drag.x <= x + long;
            drag.data = if on_thumb { drag.x - x } else { long / 2.0 };
        }
        let travel = (self.room() - long).max(1.0);
        self.go_to((drag.x - drag.data) / travel * self.furthest());
    }
}

/// `content` as `scroll` stands, cut at the edges of its box.
pub fn side_scrolled(content: El, scroll: &SideScroll) -> El {
    let [room, wide] = scroll.widths.get();
    el().w(room).clip_soft(0.0).child(
        content
            .w(wide.max(room))
            .min_w(wide.max(room))
            .live_offset(&scroll.shift),
    )
}

/// The bar of a box that `scroll` moves, as wide as the box.
pub fn side_scroll_bar(key: impl Into<String>, scroll: &SideScroll, t: &Tokens) -> El {
    let dragged = scroll.clone();
    let thumb = el()
        .absolute(0.0, 0.0)
        .size(0.0, 0.0)
        .live_rect(&scroll.thumb)
        .fill(t.border)
        .group_fill(t.border_hover);
    el().key(key.into())
        .w(scroll.room())
        .h(TRACK)
        .hover_group()
        .cursor(rune::Cursor::Default)
        .a11y_hidden()
        .on_drag_any(move |drag: &mut Drag, tx: &mut Tx| {
            dragged.drag_thumb(drag);
            tx.live_only();
        })
        .child(door::corner(thumb, Radius::Round))
}
