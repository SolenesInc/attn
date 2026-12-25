//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::Unconverted;

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &[
        "profile_create",
        "profile_delete",
        "profile_rename",
        "profile_select",
    ],
    parts: &[
        (
            "the app's warnings about terminals that recovery could not reach",
            "only the log tells of them",
        ),
        (
            "what a feature that is not converted does when its on-off setting changes",
            "the value is saved and shown",
        ),
    ],
    ..Unconverted::NOTHING
};
