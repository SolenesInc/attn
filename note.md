Two Rust tests now guard pty-host's segmenter letting go of an unterminated kitty image or OSC 133 marker once it passes its cap, so a terminal that prints one keeps its output flowing and the shared host's memory bounded. The earlier test removal had dropped the only test of this (bug a9d230c).

The verify scripts for conversation moves, monitor routing, outpost ledger resume, socket frames, terminal moves and delegation placement run through `scripts/test-go.sh` again, so their stack tests get a PTY host, and they, the PTY upgrade workflow and two feature files name only tests that exist.
