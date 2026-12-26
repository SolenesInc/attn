/// How long the person has left one screen alone, as its script asks with `attn.screenIdle`.
#[derive(Default)]
pub(crate) struct Idle {
    stirred_at: Option<f64>,
    rested: f64,
    asked: Vec<f64>,
}

impl Idle {
    pub(crate) fn rendering(&mut self) {
        self.asked.clear();
    }

    /// The spans the last render asked about, in seconds.
    pub(crate) fn asked(&self) -> &[f64] {
        &self.asked
    }

    /// Whether the person has left the screen alone for `seconds`, which the render running now
    /// draws again for.
    pub(crate) fn ask(&mut self, seconds: f64) -> bool {
        if !self.asked.contains(&seconds) {
            self.asked.push(seconds);
        }
        self.has_rested(seconds)
    }

    pub(crate) fn has_rested(&self, seconds: f64) -> bool {
        self.rested >= seconds
    }

    /// The person moved the pointer over the screen or pressed a key in it. Says whether that
    /// changes an answer.
    pub(crate) fn stir(&mut self, now: f64) -> bool {
        self.stirred_at = Some(now);
        self.asked.iter().any(|&seconds| self.has_rested(seconds))
    }

    /// Counts up to `now`. Says whether an answer changed, and in how many seconds the next one
    /// does.
    pub(crate) fn follow(&mut self, now: f64, is_dragging: bool) -> (bool, Option<f64>) {
        if self.asked.is_empty() {
            (self.stirred_at, self.rested) = (None, 0.0);
            return (false, None);
        }
        if is_dragging {
            self.stirred_at = Some(now);
        }
        let rested = now - *self.stirred_at.get_or_insert(now);
        let was = std::mem::replace(&mut self.rested, rested);
        let changed = (self.asked.iter()).any(|&s| (was >= s) != (rested >= s));
        let next = (self.asked.iter())
            .filter(|&&s| rested < s)
            .map(|s| s - rested)
            .reduce(f64::min);
        (changed, next)
    }
}
