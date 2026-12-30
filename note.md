The tests' stand-in for a Codex terminal now keeps reconnecting when its connection breaks, as the real Codex does.

attn runs one Codex server for all Codex terminals of a profile and replaces it when attn is updated. A terminal can be in the middle of taking its conversation back up when that server stops. The real Codex 0.180.0 treats a broken connection, or a server that says it is shutting down, as temporary and retries for up to 120 seconds. The stand-in took the first broken connection as a final "this conversation is unavailable".

So the test that updates attn from the last release under live agents failed now and then, although attn did nothing wrong: once on macOS for `36d9996a2e`, and in 1 of 5 runs on Linux. With the correction it passed 21 of 21.

A definite refusal, such as a conversation that does not exist, still ends the stand-in's conversation. attn itself does not change.
