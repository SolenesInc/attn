# The agent bench starts agents again

Every agent-bench run stopped before its agent started, because the daemon now keeps a WebSocket client to one profile and `wsctl` never said which one it meant. `wsctl` now names its profile when it connects: `add-session --profile`, or `WSCTL_PROFILE` for any command. The bench passes each run's own profile, so parallel runs stay apart.

No product code changes.
