The Go daemon and the Rust daemon are no longer compared with each other.

Every machine has run the Rust daemon since 26 December, and the Go daemon is about to be deleted. Until now the repository still carried the programs that ran both side by side: on made-up data every night, on practice switches of a copied home, and on lists of commands. They had one job, to show that the switch was safe, and it is done. About 51,500 lines go.

What stays, and what changes for you:

- The Rust tests still play the answers that the Go code once printed, from the JSON files in `rust/*/testdata`. When you change such an answer on purpose, edit the file. The chat tests can write theirs anew: run the one test with `ATTN_PLAY_RECORD=1`.
- Editing a prompt or the text of a command no longer means regenerating two files of checksums, `prompts.json` and `catalog_builtin.json`. They only told whether Go and Rust rendered alike.
- `scripts/daemonperf` now measures a daemon `-before` and `-after` a change.
- The nightly CI run loses the job "Beside the Go daemon", 23 to 28 minutes of a runner.

A change to stored data is still refused until the Go daemon itself is gone, because the way back to it reads the same databases.
