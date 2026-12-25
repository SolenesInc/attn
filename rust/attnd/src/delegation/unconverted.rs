//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use attn_foundation::setting;

use crate::daemon::{Step, Unconverted};

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &[
        "delegate",
        "delegate_status",
        "delegation_preferences_get",
        "delegation_preferences_save",
        "set_machine_groups",
        "set_session_routing",
    ],
    socket: &["delegate", "delegate_status"],
    catalog: &[
        "delegate",
        "delegate roles",
        "delegate roles add",
        "delegate roles apply",
        "delegate roles copy",
        "delegate roles disable",
        "delegate roles enable",
        "delegate roles history",
        "delegate roles install",
        "delegate roles rm",
        "delegate roles rollback",
        "delegate roles set",
        "delegate roles show",
        "delegate status",
    ],
    steps: &[Step::ResumePendingDelegations],
    settings: &[&setting::DELEGATION_ROUTING],
    ..Unconverted::NOTHING
};
