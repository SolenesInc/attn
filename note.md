# Three tests of the Rust job no longer fail by chance or on a Mac

Only tests changed.

| Test | Why it failed | Now |
|---|---|---|
| Moving a home to another machine | On a Mac it expected a systemd unit, which attn installs only on Linux | It checks the unit only on Linux. The moves, kills and rollbacks still run on a Mac |
| A failing consumer of the event log is tried again | On a slow machine it ended the wait for the retry before the retry was armed | It waits until the retry is armed |
| A git call whose child keeps its pipes open | It stopped the clock while git could still run, and the clock jumped to git's time limit | It stops the clock once git has ended |
