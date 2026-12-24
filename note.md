Nothing changes for a user yet: the running daemon still keeps its data with Go. This adds the last parts of attn's store of sessions and profiles written in Rust. The Rust daemon starts using them in the next landing.

What the Rust store can now read and write:

| Part | What it holds |
|---|---|
| The session ledger | Every session, open and closed: how one closes and opens again, pages of old sessions with their counts, which sessions a name could mean, and what goes when a session is removed for good |
| Pull requests of a session | Which session worked on which pull request, and its last known state |
| Successions | One session takes over from another: its place on the desktop, its conversation, its crew member and its label move in one step |
| Terminals | Links through which a terminal is viewed, and commands that wait for a new terminal |
| The store of one profile | The same store as one profile sees it. A session, desktop or tile of another profile is refused or not there |
| Backups | A dated copy of the home |

```mermaid
flowchart LR
    D[Rust daemon] --> P[Store of one profile]
    P -->|only what this profile owns| S[Store]
    D --> S
    S --> H[(home.db)]
    S --> M[(machine.db)]
    S --> C[(mirror.db: copies from another home)]
```

The Rust answers as Go does, also where Go is odd. One difference is deliberate: when a backup cannot copy the whole home, Rust reports an error and keeps no file. Go does not look at whether the copy reached the end. `rust/attn-store/LEFT_OUT.md` names every other difference, and the calls of one profile's store that wait for tables that are not converted.

This also closes gaps that readers of the earlier parts found: they broke the Rust on purpose, and some of the breaks went unnoticed. The written scenes notice them now.

As before, Go prints what it answers in written scenes and the Rust must say the same, and a test sends 30,000 made-up calls to both stores and compares each answer, event and row. The one difference left is the last digit of a search score.

Two readers who did not write the code read it beside its Go. They found no wrong answer. One found three calls missing from the store of one profile, and these are here now. All tests of the store passed on a Mac.

No app or release contains this code.
