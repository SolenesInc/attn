# Fake programs in the Rust tests can no longer be "busy" when a test runs them

A Codex adapter test turned main red with "text file busy". The test wrote a small script and ran it at once. Another test was starting a program at that moment, and its half-started child still held a copy of the open script. Linux refuses to run a file that anybody has open for writing.

A shell now writes these scripts, so the test process never has one open for writing and has nothing to pass on. The Codex, OpenCode, chat and harness host tests all write their fake programs this way.

I forced the collision by holding children between their start and their program, and by writing a long script:

| How the script is written | Failed runs |
|---|---|
| By the test process, as before | 30 of 250 |
| By the test process, then renamed into place | 27 of 250 |
| By a shell | 0 of 250 |

Only test code changes.
