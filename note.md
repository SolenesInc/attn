A Wire test's `settle()` returned while an accepted delegation was still on its way to a terminal, so tests found a session without one.

An accepted delegation now holds the test's step clock until its operation ends. It lets go while it waits for something outside the daemon or for a timer: an outpost that is away, a plugin that has not registered its harness, the agent's first turn, and the delay before it saves its result again. Mail for a seed whose tender waits for its plugin lets go for that wait too. Production has no step clock.

Ten more Wire tests run the daemon as a program.

Checks:

- Each of the ten passes 5 of 5 on this base, none slower than 1.7 s.
- Sharded internal/daemon and cmd/attnd, the stack of four commits (c4f4e085e9) against 79636ce31e: 2263 pass and 5 fail, against 2265 pass and 3 fail. The same 3 fail on both. The other two passed on that base: TestAModuleFolderReplacedAtOnce... failed on an earlier base too and 0f4f94f418 has since fixed it, and TestAnAlwaysAnsweredInAChatOnAnOutpost... timed out once and then passed 30 of 30 on both sides.
- Two independent reads (Sonnet) found no P0 or P1. They name waits that keep the hold although they depend on something outside, such as a plugin that is asked to create a worktree. No current test reaches them.
