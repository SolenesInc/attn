use rune::Tx;

/// How long an armed control waits for the press that confirms it: a tripwire about ten times the
/// few hundred milliseconds a confirming click takes.
const ARM_SECONDS: f64 = 4.0;

/// How long a confirmed control shows its flare, during which further presses do nothing.
const BREAK_SECONDS: f64 = 0.62;

/// Where a control that asks for a second press stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Arming {
    /// Its next press confirms it.
    Armed,
    /// It was confirmed, and flares.
    Breaking,
}

/// The one control of a list that waits for the press that confirms it, or flares after it.
#[derive(Default)]
pub struct Armed {
    held: Option<Held>,
}

struct Held {
    key: String,
    phase: Arming,
    until: f64,
    focus: Option<String>,
}

impl Armed {
    /// The key of the control that is armed or flares, and which of the two.
    pub fn held(&self) -> Option<(&str, Arming)> {
        (self.held.as_ref()).map(|held| (held.key.as_str(), held.phase))
    }

    /// Where the control keyed `key` stands, when it is the one held.
    pub fn phase(&self, key: &str) -> Option<Arming> {
        (self.held()).and_then(|(held, phase)| (held == key).then_some(phase))
    }

    /// A press on the control keyed `key`: whether what it starts, starts now. The first press
    /// only arms it, unless it starts `at_once`, and a press while it flares does nothing.
    pub fn press(&mut self, key: &str, at_once: bool, tx: &mut Tx) -> bool {
        let now = tx.clock();
        let (phase, lasts) = match self.phase(key) {
            Some(Arming::Breaking) => return false,
            None if !at_once => (Arming::Armed, ARM_SECONDS),
            _ => (Arming::Breaking, BREAK_SECONDS),
        };
        self.held = Some(Held {
            key: key.to_owned(),
            phase,
            until: now + lasts,
            focus: (tx.focused())
                .filter(|focused| !within(focused, key))
                .map(str::to_owned),
        });
        tx.wake_at(now + lasts);
        phase == Arming::Breaking
    }

    /// Lets go of the control that is armed: whether one was.
    pub fn disarm(&mut self) -> bool {
        let armed = matches!(self.held(), Some((_, Arming::Armed)));
        if armed {
            self.held = None;
        }
        armed
    }

    /// [`Self::disarm`], for the control keyed `key` only.
    pub fn disarm_key(&mut self, key: &str) -> bool {
        self.phase(key).is_some() && self.disarm()
    }

    /// Lets go once its time is over, or once the keyboard moved elsewhere from an armed control:
    /// whether it did.
    pub fn poll(&mut self, now: f64, focused: Option<&str>) -> bool {
        let over = self.held.as_ref().is_some_and(|held| {
            let wandered = held.phase == Arming::Armed
                && focused != held.focus.as_deref()
                && !focused.is_some_and(|focused| within(focused, &held.key));
            now >= held.until || wandered
        });
        if over {
            self.held = None;
        }
        over
    }
}

fn within(focused: &str, key: &str) -> bool {
    (focused.strip_prefix(key)).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}
