//! Which way a wheel gesture over a program that tracks the mouse goes.

use rune::{GesturePhase, WheelEvent};

/// The points one wheel event turns, positive moving content down or right.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Turn {
    Rows(f32),
    Columns(f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    UpDown,
    Sideways,
}

/// How long after its last event a swipe that reports no phases is over, as long as Rune waits.
const PAUSE: f64 = 0.1;

/// A swipe keeps the way that was stronger when it had travelled a column, through its
/// momentum. A mouse wheel's notch goes the stronger way of its own event.
#[derive(Debug, Default)]
pub(super) struct WheelGesture {
    touching: bool,
    turned_at: f64,
    way: Option<Way>,
    dx: f32,
    dy: f32,
    held_dy: f32,
}

impl WheelGesture {
    pub(super) fn turn(&mut self, event: &WheelEvent, column_w: f32, now: f64) -> Turn {
        let began = event.phase == GesturePhase::Began && !event.momentum;
        let goes_on = self.touching || event.momentum || now - self.turned_at <= PAUSE;
        if began || event.notch || !goes_on {
            *self = WheelGesture::default();
        }
        self.touching = (began || self.touching) && event.phase != GesturePhase::Ended;
        self.turned_at = now;
        match self.way {
            Some(Way::UpDown) => Turn::Rows(event.dy),
            Some(Way::Sideways) => Turn::Columns(event.dx),
            None => self.choose(event, if event.notch { 0.0 } else { column_w }),
        }
    }

    fn choose(&mut self, event: &WheelEvent, settles_at: f32) -> Turn {
        self.dx += event.dx;
        self.dy += event.dy;
        self.held_dy += event.dy;
        let sideways = self.dx.abs() > self.dy.abs();
        let settled = self.dx.abs().max(self.dy.abs()) >= settles_at;
        if settled {
            self.way = Some(if sideways { Way::Sideways } else { Way::UpDown });
        }
        match (sideways, settled) {
            (true, true) => Turn::Columns(self.dx),
            (true, false) => Turn::Rows(0.0),
            (false, _) => Turn::Rows(std::mem::take(&mut self.held_dy)),
        }
    }
}
