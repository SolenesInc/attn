`agent peek` and `agent close` are now held to this: a session-id prefix that another profile's session shares still names the caller's own session. The daemon does it since 521b3ce8fa, without a test.

| Command, with the prefix `shared-` in two profiles | Before 521b3ce8fa | Now |
| --- | --- | --- |
| `agent peek` | "matches more than one session" | reads the caller's own |
| `agent close` | "matches more than one session" | closes the caller's own; the other stays |

The test passed 5 times in a row, and failed on each command when that command's half of the fix was undone. Only a test is added.
