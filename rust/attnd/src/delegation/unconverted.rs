//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::{Step, Unconverted};

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &["delegate", "delegate_status"],
    socket: &["delegate", "delegate_status"],
    catalog: &["delegate", "delegate status"],
    steps: &[Step::ResumePendingDelegations],
    parts: &[
        (
            "showing where the delegations of a session go once a routing is set on it",
            "the routing is stored and not shown",
        ),
        (
            "installing the workflow skill, and refreshing it when the roles change",
            "an install is refused, as on a machine without a harness, and the installed skill stays as it is",
        ),
    ],
    ..Unconverted::NOTHING
};
