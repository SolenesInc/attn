The tests that kill the Rust daemon in the middle of a chat no longer fail by chance on a Mac.

These tests hold the daemon at a chosen moment and kill it there, then start a new daemon and compare what a person sees with what the Go daemon shows. The test let go of the daemon right after it sent the kill. On a Mac the kill takes a moment to land, so the daemon sometimes went on and told that a turn had ended before it died. The test now holds the daemon until the next one starts. With a kill delayed by 100 ms, 11 of these tests failed in every run before, and all pass now.

A new test shows what happens when a chat is launched again while its close still ends the agent program. Go refuses it with "the chat is closing", and the Rust daemon gives the same answer. A person does not meet this in attn, because a closed chat cannot be reopened.

Only tests change. The Rust daemon is still in no app or release.
