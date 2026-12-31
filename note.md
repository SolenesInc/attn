The chat wire test that checks two messages sent to a working agent no longer reads the screen during the brief idle gap between runs.

When a working agent finishes its first run before answering a steer, the chat holds off on starting the next run until the steer reply arrives. During that moment the screen shows the chat as idle with both messages still queued and no attn lines yet. Because the test waited only for the screen to become idle, it could stop on that earlier frame and miss both lines.

The test now waits for an attn row on the screen before waiting for the chat to settle as idle, matching the sibling Pi test in the same file.
