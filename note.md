The Rust daemon is written by converting the Go daemon file by file, while the Go daemon keeps changing on `main`. Until now nothing said which version of the Go the Rust matches, so a change on `main` could be missed.

`rust/converted.toml` now names one Go commit and the Go packages and files that are converted as they stand at that commit. A script shows what `main` changed in them since, so that someone can port it and move the commit forward:

```
$ go run ./scripts/rust-catchup -summary internal/pausepoint
2b2fa23c2b of 2026-12-23 is converted, 0.6 days behind origin/main

== internal/pausepoint  +5 -0
  58664e4e34 2026-12-23 Deliver moved leaves with the first arrangement showing their destination
  ...
```

Without `-summary` it prints the diff to port as well. It also names new files that appeared in a listed package, because each one needs a decision: convert it, or leave it out.

```mermaid
flowchart LR
  main[Go on main] -->|changes since the commit| script[scripts/rust-catchup]
  list[rust/converted.toml: one commit, the converted files] --> script
  script -->|diff to port| rust[Rust daemon]
  rust -->|once ported, move the commit| list
```

Whoever converts another package adds it to the list in the same landing. Many files are listed because only part of them is converted, so the script can show a change in a part the Rust daemon does not have. The Rust daemon names those parts itself, and it still ships in no app or release.
