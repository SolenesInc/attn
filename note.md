# The comparison of the Go and the Rust daemon no longer races with a backup

The Rust job on Linux asks a Go and a Rust daemon the same questions and compares the answers. It was red, because it moved the test clock while the Rust daemon was still copying the backup it takes at its start. The event about that backup then counted as unread in one daemon only.

The test now waits until both daemons have settled before it moves the clocks. Only a test changed.

| `TestBothDaemonsAnswerAlike` on a loaded machine | Failed |
|---|---|
| Before | 4 of 4 |
| Now | 0 of 3 |
