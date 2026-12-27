Landing a change to the native app waits less: the gate now compiles the app once to check it, not twice.

Before, `make check-native` first ran Cargo's type check over the whole app and then clippy, the linter, over the crates that the landing changed. Clippy type-checks everything itself, and Cargo keeps the results of the two apart. So the app's biggest crate, 290,000 lines, went through the compiler's front end twice. Now one clippy run covers the whole app, as the checks of the daemon and of the CLI already do.

| One edit in | Before | Now |
| --- | --- | --- |
| the app's main crate | 27 s | 15 s |
| the main crate, when attn's crates are built from nothing | 168 s | 90 s |
| the crate of shared controls alone | 14 s | 14 s |
| the protocol alone | 18 s | 22 s |

Measured on 27 December 2026 on a quiet Linux machine with 12 threads. The protocol row is slower because such a landing ran no clippy at all before.
