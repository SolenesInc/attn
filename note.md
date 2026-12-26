# The Rust daemon is the attnd of every build

`make build`, and with it every app, outpost and release, now builds `rust/attnd`. Until now the Rust daemon ran in tests only: it refused the data folder, the port and the programs of an installed attn. Those refusals are gone, and so is the build for one named instance. A guard refuses to pack an attnd without the Notebook sync program, or the Go daemon.

The user agreed to the switch and updates their own attn themselves.

## The way back

The way back is the commit before this one. No target builds the Go daemon into an app, because two daemons of one commit look the same to attn.

## CI

- The jobs that build the app compile attnd from source: 14 minutes on a cold cache on Linux, and 44 of the 60 minutes of a cold `make build-app` on GitHub's Mac. They get the time for it.
- The module tests of the app's build take the attnd that it has built instead of a second one.
- `TestAReasonThatChangesWhileTheConversationSettlesReachesTheApp` was skipped because the Go daemon fails it. It runs now.

## Checked

- The whole test list on landing-runner and on GitHub's Linux and macOS, the comparison of Go and Rust, and the build for old glibc. These ran on the version before the last change to the CI files, with the same daemon.
- The app's scenarios on this commit: 9 pass on Linux and 12 on macOS. None fails; the others cannot run on that system.
- What CI skips, by name: no test is skipped that ran before the switch. Three tests that judge the Go daemon alone are gone.
