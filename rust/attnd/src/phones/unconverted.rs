//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::Unconverted;

pub const UNCONVERTED: Unconverted = Unconverted {
    gateway: &["ask_command_open"],
    parts: &[
        (
            "watching a chat from a phone",
            "every watch and every read of rows answers that the session has no chat, as Go does for a session without one; courier_ack and courier_close have nothing to do. The queue of a phone's chat frames and closing its watches with the connection come with the chats",
        ),
        (
            "a phone's terminal on an outpost that went away",
            "no terminal of an outpost can be shown yet: the feature that converts them opens it again once the outpost answers",
        ),
        (
            "pushes about a bot's chat",
            "no chat can be watched yet, so bot_chat_seen says that nobody looks at one",
        ),
        (
            "the harnesses of plugins in a card's data",
            "harness_catalog lists no harness yet, so a card names those built in; it is to read harness_catalog once that lists them",
        ),
    ],
    ..Unconverted::NOTHING
};
