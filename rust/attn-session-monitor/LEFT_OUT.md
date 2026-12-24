# What this crate leaves out of internal/sessionmonitor

Nothing is left out. These answers and habits differ from Go's.

## How it is called

- Await each call to its end. Go runs a method to its end. A future of `place`, `publish`, `classify_stop` or `settle_conversation` that is dropped can stop between a change and the save of it.
- Go's `Do` is `Monitor::decide`, because `do` is a word of Rust.
- `Start::launch` is a future, and `Registry::start` awaits it before the monitor exists. Go calls `Launch` under its locks.
- The facts that `Host::conversation` gets name no kind. The host sets it.
- The `fact:` tags of Go's views, which its daemon reads by reflection, are not here. The conversion of that part of the daemon decides what takes their place.

## Answers that differ

- A text that attn places is typed without a lock on the monitor. The user's keys wait for its Enter as they do in Go, and other calls do not wait: a report that arrives between the text and its Enter is taken then, and in Go after the Enter.
- A delivery whose driver run or conversation changes while the live terminals are asked for is refused. Go asks for them under its lock, so there the change waits. A harness that starts again in that time defers the delivery, and so does a question, a fence, a reset or a compact before a close that comes before the harness is asked to take it.
- Only the time since the user typed or was active is measured on the monotonic clock, as Go measures it. The transcript's quiet window, discovery deadline and duplicate window use the wall clock, because a wrong one after the machine's clock is set heals by itself.
- A report that arrives while `Registry::reuse` awaits the launch of a session the store does not know is lost. Go holds its lock there. None of the 847 starts recorded from Go's Wire tests was of such a session.
- A save of the conversation's progress that equals the last one is not written again. Go compares pointers and writes some twice.
- Times in the saved JSON are in UTC. Go writes them in the machine's zone. Both read either.
- Monitors are visited in the order they started. Go's order is random.
- Every watcher of a transcript polls on one beat of 500 ms, so the first poll can come sooner than 500 ms. Go counts from the start of each watcher.
- An unchanged transcript is looked at on one thread for all watchers. A look that waits 20 ms behind another gets its own.
