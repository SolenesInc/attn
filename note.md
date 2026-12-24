# End a spare's program before its folder goes, and close Claude's config before it takes the old one's place

Three P1 findings on the converted adapters, from the review in `s-ts6m7r`. Nothing that runs today calls this code; the Rust daemon does so once its sessions and terminals are converted.

| Finding | Fix | Shown by |
| --- | --- | --- |
| Claude's config was replaced before the copy was closed | Closed and checked first, as Go does. Codex's config line too | Reading: no file system here fails at close |
| User folders were read on the pool that a stop waits for | `files::outside` for the config, its lock, the conversation search, and the look at the user's programs | Reading, and the existing tests of each |
| A dropped spare or answer left its program running while its folder went | One task keeps both. It ends the program, then removes the folder | Two new tests with a stand-in program: both fail on the old code, 40 of 40 runs pass on the new |

`query::prewarm` now reports a spare that did not start only once its program has exited. Go reports it at once.

Checks on Linux: clippy, the tests of the four crates touched, Go's Claude adapter tests, `make lint-go`. **No Mac run yet**: the Mac runners have a queue. A run of this commit follows, and the checks on `s-zt55a3` wait for it.
