Ten more Wire tests run the daemon as a program: seven that needed `settle()` to wait for mail, and three that needed a delegate's first-turn limit on the step clock (3dbfce568e).

TestAQuickCaptureOutlastsFailedStartsUntilTheMemberIsUp had stopped testing failed starts. Its member had no harness, so attn refused each start before it looked for the missing launch directory. The member now has one, the test checks that the directory is what refuses the start, and it steps the clock once per attempt so that all three run.

Checks:

- Each of the ten passes 5 of 5 on this base, none slower than 1.7 s.
- Sharded internal/daemon and cmd/attnd, the stack of four commits (c4f4e085e9) against 79636ce31e: 2263 pass and 5 fail, against 2265 pass and 3 fail. The same 3 fail on both. The other two passed on that base: TestAModuleFolderReplacedAtOnce... failed on an earlier base too and 0f4f94f418 has since fixed it, and TestAnAlwaysAnsweredInAChatOnAnOutpost... timed out once and then passed 30 of 30 on both sides.
- An independent read (Sonnet) found no P0 or P1.
