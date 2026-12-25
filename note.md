# The Rust job runs as three jobs side by side

No test was left out. The Rust daemon is in no app, package or release.

| Job | Linux | Mac | Limit |
|---|---|---|---|
| Crates | 21 to 31 min | 30 to 53 min | 120 min |
| Daemons | 31 to 37 min | 37 min | 120 min |
| Build for old glibc | 19 to 21 min | not run | 60 min |

A run on a Mac now takes two Mac runners instead of one.

The event bus in Rust also arms the retry of a failed consumer before it logs the failure. A test relied on that order and could fail by chance.
