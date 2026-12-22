A Wire test's `settle()` returned while the daemon was still classifying how an agent's turn ended, or while the fake Claude was still taking a prompt. Tests then read a state or a ring too early.

Both now hold the test's step clock. The classification lets go while it waits for Claude to write the turn to its transcript: up to two seconds, and it depends on the agent. Without that, about 18 tests ran seconds slower. Production has no step clock, so there each call is a nil check.

Checks:

- Ten tests that a first version slowed to 3 to 11 s now take 0.4 to 3 s.
- Sharded internal/daemon and cmd/attnd, the stack of four commits (c4f4e085e9) against 79636ce31e: 2263 pass and 5 fail, against 2265 pass and 3 fail. The same 3 fail on both. The other two passed on that base: TestAModuleFolderReplacedAtOnce... failed on an earlier base too and 0f4f94f418 has since fixed it, and TestAnAlwaysAnsweredInAChatOnAnOutpost... timed out once and then passed 30 of 30 on both sides.
- Two independent reads (Sonnet) found no P0 or P1.
