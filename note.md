Puts the event bus's poll, retry and trim timers on the daemon's clock, and lets a durable consumer hold that clock while it has work, so a program-mode settle waits for the bus (seed s-bkcg5h). Production keeps real time through a nil clock.

The lagging garden consumer test guards the boot wake again: with the initConsumer wake removed it fails 5 of 5 (cursor 15, head 33 or 34), with it 400 of 400 pass under -race, 360 of them under load.

That test also flaked: 2 of about 910 -race runs failed with "no process reached pause point bus-announce". It lifted the commit refusal while the old daemon still ran, so that daemon could stamp a mail attempt and be killed before it started the member, and the next daemon waited out the 5 minute attempt delay. Forcing that order fails 4 of 4 with the old test and passes 4 of 4 with commits refused until the old daemon is gone.

Paired sharded internal/daemon and cmd/attnd runs, side by side, taken before the test-order fix and before the timer is re-armed ahead of the hold's release: change 2096 run, 1 failed; base 2157 run, 3 failed; none in common; median time ratio 1.03. The change's one failure passes 25 of 25 on both sides. One shard of the change stopped at a hang that origin/main has too (TestAClearedConversationsSnoozeStillWakes, s-x9bqeq); the 60 tests it cut off pass.
