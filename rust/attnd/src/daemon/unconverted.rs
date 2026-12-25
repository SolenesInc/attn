//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::Unconverted;

pub const UNCONVERTED: Unconverted = Unconverted {
    jobs: &["attnx_release_check"],
    parts: &[
        (
            "a client that leaves its profile ends its chats there",
            "no client can hold one yet: the feature that converts them registers a left_profile",
        ),
        (
            "the client of a Mac keeps its terminals when it changes its profile",
            "no such client is let in",
        ),
        (
            "the agents' own state for a client that changes its profile",
            "the app keeps showing that of the profile it left",
        ),
        (
            "what a feature that is not converted does when its on-off setting changes",
            "the value is saved and shown",
        ),
    ],
    ..Unconverted::NOTHING
};
