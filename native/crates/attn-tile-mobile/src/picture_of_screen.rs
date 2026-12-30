//! The picture of the screen that goes with a message to an agent. The keyboard covers a part of the
//! screen while the person writes the message, so the picture waits until it is gone.

/// How long a screen stands still after its keyboard went or its size changed.
const STILL: f64 = 0.35;
/// The longest that a message waits for its picture.
const PATIENCE: f64 = 1.5;
/// The longer side of a picture, in pixels: more is scaled down before a model reads it.
const LONG_SIDE: f32 = 1568.0;

#[derive(Default)]
pub struct PictureOfScreen {
    asks: Vec<String>,
    asked_at: Option<f64>,
    stirred_at: f64,
    is_resized: bool,
    size: (f32, f32),
    device_scale: f32,
}

pub enum Due {
    Nothing,
    After(f64),
    Now(Vec<String>),
}

impl PictureOfScreen {
    pub fn resized(&mut self, size: (f32, f32), device_scale: f32) {
        self.is_resized = self.is_resized || size != self.size;
        (self.size, self.device_scale) = (size, device_scale);
    }

    pub fn wait_for(&mut self, ask: String) {
        self.asks.push(ask);
    }

    pub fn let_go(&mut self) {
        self.asks.clear();
        self.asked_at = None;
    }

    /// The messages whose picture is due at `now`. `writes` says whether a field has the keyboard.
    pub fn due(&mut self, now: f64, writes: bool) -> Due {
        if std::mem::take(&mut self.is_resized) || writes {
            self.stirred_at = now;
        }
        if self.asks.is_empty() {
            return Due::Nothing;
        }
        let asked_at = *self.asked_at.get_or_insert(now);
        let left = (self.stirred_at + STILL - now).min(asked_at + PATIENCE - now);
        if left > 0.0 {
            return Due::After(left);
        }
        self.asked_at = None;
        Due::Now(std::mem::take(&mut self.asks))
    }

    /// How many pixels a point takes.
    pub fn scale(&self) -> f32 {
        let long = self.size.0.max(self.size.1).max(1.0);
        (LONG_SIDE / long).clamp(1.0, self.device_scale.max(1.0))
    }
}
