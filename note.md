The test of pinning a conversation no longer hangs now and then. Nothing changes in attn itself.

When you pin a conversation, attn records the pin, then makes its own copy of the transcript. It tells the app after each step that the list of kept conversations changed. When the machine is busy, attn sends those two messages as one, after the copy exists. That is on purpose: the app only needs to know that it should read the list again.

The old test waited for exactly two messages, so it waited for a minute and failed whenever they merged. That turned a nightly macOS run red. The new test does what the app does: it reads the list again on each message until the copy shows. It moved from Go to Rust, where the daemon's tests now live.
