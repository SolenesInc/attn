//! When the person last acted on the app's windows, which the windows' input hooks tell.

use std::cell::{Cell, RefCell};

use attn_client::Commands;
use rune::time::Instant;
use rune::{Tx, WindowKeyEvent, WindowPointerEvent, WindowPointerKind};

thread_local! {
    static LAST: Cell<Option<Instant>> = const { Cell::new(None) };
    static DAEMON: RefCell<Option<Commands>> = const { RefCell::new(None) };
}

/// Tells `daemon` of each input from now on, so that it knows how long the person was away.
pub(crate) fn report_to(daemon: Commands) {
    DAEMON.set(Some(daemon));
}

/// The person gave a window an input that is no act, such as a move of the pointer.
pub fn heard() {
    DAEMON.with_borrow(|daemon| {
        if let Some(daemon) = daemon {
            daemon.heard_input();
        }
    });
}

/// The person pressed a key or a button, or turned the wheel, at `at`.
pub fn acted(at: Instant) {
    LAST.set(Some(at));
    heard();
}

/// A driver or a test acts as the person does, now.
#[expect(
    clippy::disallowed_methods,
    reason = "a person's acts are timed on the platform's monotonic clock"
)]
pub fn acted_now() {
    acted(Instant::now());
}

pub(crate) fn key(event: &WindowKeyEvent) {
    if event.pressed() && !event.repeat() {
        acted(event.input_time().unwrap_or(event.at()));
    } else {
        heard();
    }
}

pub(crate) fn pointer(event: &WindowPointerEvent) {
    match event.kind() {
        WindowPointerKind::Down | WindowPointerKind::Scroll => {
            acted(event.input_time().unwrap_or(event.at()));
        }
        _ => heard(),
    }
}

/// The act a handler runs for, or the last one before it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Act(Option<Instant>);

impl Act {
    pub(crate) fn of(tx: &Tx) -> Act {
        Act(tx.input_time().or(LAST.get()))
    }

    /// Whether the person has acted since.
    pub(crate) fn is_past(self) -> bool {
        LAST.get() > self.0
    }
}
