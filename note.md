# The Rust daemon reads faster, and its tests fit CI

The Rust daemon is being built next to attn's Go daemon. The normal app, its packages and every release carry the Go
daemon as before, and it calls none of this code, so nobody's attn changes with this landing.

**A command reads beside the database.** Every read of a command crossed to a database thread and back. Now the work
moves to the database for its reads and goes back when it waits.

| Action | Crossings before | after | CPU before | after | Go |
| --- | --- | --- | --- | --- | --- |
| Show a seed | 50 | 5 | 3.0 ms | 1.0 ms | 1.4 ms |
| Add a note to a seed | 35 | 11 | 2.7 ms | 2.0 ms | 2.3 ms |
| Connect an app | 56 | 3 | 8.0 ms | 4.5 ms | 6.0 ms |
| Launch an agent | 553 | 126 | 41 ms | 28 ms | 28 ms |

Medians of five on one Linux machine, with an empty home.

**Memory** follows Go's two settings of glibc's allocator.

**A Notebook folder that leaves the sync** is forgotten, so it does not count as in sync when it comes back.

**The test list of the Rust daemon fits CI.** It runs in batches of 500, because 800 at a time came within 103 seconds of the
limit, and each batch has the module checker. The backup's test no longer races with the removal of a closed chat's log.
