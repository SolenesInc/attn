# The Linux test machines build a small change in seconds again

landing-runner and attn-linux compiled the whole `attnd` crate from nothing at every change, however small. The cause is one variable: Cargo keeps no compiler state while `CI` is set, and the runner sets `CI=true` for everything it starts there. It now builds the app without `CI`. Scenarios still run with it.

Build after a small edit in `attnd`, debug daemon:

| Where | With `CI` | Without `CI` |
| --- | --- | --- |
| oma, plain Cargo | 176 s | 15 s |
| landing-runner, daemon | not measured alone | 28 s |
| landing-runner, whole `real-app:linux build` | not measured alone | 68 s |

The first build after this change compiles everything once more, because Cargo treats the two modes as different builds.
