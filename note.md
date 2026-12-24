Nothing changes for a user yet: the running daemon still keeps its data with Go. This adds the next four parts to the same store written in Rust, and nothing calls them until the Rust daemon does.

What the Rust store can now read and write:

| Part | What it holds |
|---|---|
| Documents | Documents that commit together with events and other rows, live documents with their operations, and what attn keeps beside a note |
| Files and pull requests | Worktrees, saved checkouts, files in use, pull requests with their details and refresh times, repositories, recent locations, and the paths and databases of a home that moves |
| Sessions | A session with its names, its launch, its conversation, what it is doing, its costs, its last screen and how it closes |
| Profiles and desktops | Profiles with their settings, the desktops of a profile and where each terminal, tile and session sits in them, the desktop that a launch goes to, and what is deleted with a profile |

The Rust answers as Go does, also where Go is odd. A few differences are deliberate, and `rust/attn-store/LEFT_OUT.md` names each. The one with an effect: a text that is not UTF-8 cannot be stored in a live document, so whoever opens such a file has to refuse it. Go would store it changed.

Two tests compare the stores. In the first, Go prints what it answers in written scenes, and the Rust must say the same. In the second, a test sends 30,000 made-up calls to both, and compares each answer, each event and each row. The one difference left is the last digit of a search score, because Go computes a logarithm with its own code.

Five readers who did not write the code read the files beside their Go. They found no serious difference. They also broke the Rust on purpose in about 110 places, and some of those breaks went unnoticed. The scenes for the profiles that notice them are here. Those for the files and the sessions follow in the next landing.

The first three parts also passed their tests on a Mac. No app or release contains this code.
