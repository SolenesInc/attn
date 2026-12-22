# Judge when mail may ring again on the daemon's clock

Part of the wall-clock sweep on s-bkcg5h. Production does not change: its clock is nil, and every changed line reads real time as before.

**What changes**

- The inbox stamps a ring, and decides whether the next one is due, on the clock that arms its retry timer. Before, a test that stepped the clock five minutes made the timer fire and find the ring still early.
- "Was this message rung since it was saved?" compares two stamps from that same clock.
- The quiet window after a keystroke and an auto-settle's fire time use it too.
- The steer test waits until its agent is idle before it steers it. That race was already on main: with the session resolver delayed by 50 ms, main fails 6 of 10; the new test passes 10 of 10.

**Checks**

- 24 tests of the class tried as real programs, three times each: 28 of 72 pass with the change, 10 of 72 without. They stay in-process here; s-6keh91 converts them.
- Paired sharded runs of internal/daemon and cmd/attnd, change and base. Both hit the 40-minute shard limit, so the 538 daemon tests they missed ran afterwards on the change, together with every mail test: 817 pass, 1 fails.
- The failures only the change showed: the steer test (a real mistake in the first version, fixed here), and two stack tests that then passed 8 of 8 on both sides.
- That 1 failure, TestAVerdictsFollowUpStaysTypedWhenTheUserSnoozesBeforeTypingAndSettlesAfter, fails 1 of 20 on both sides.
- internal/sessionmonitor with -race and make lint-go pass.
