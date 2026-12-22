The daemon's limit on a bridge peer that never answers now runs on the step clock (`bridge-answer`), so a test can step past it instead of waiting 10 real seconds. `lifetimelint` covers `internal/bridge` and refuses a socket deadline computed from `time.Now()`.

In stepped time, phone push, the attention supervisor and the view data sets no longer take a snooze or a push mute as over before the session wakes. Production behavior does not change.
