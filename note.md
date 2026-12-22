Main's "PTY upgrade" job is red since 5c90dcb0bb. That commit had the step clock's hub greet every process with the steps so far. Released daemons (v0.15.0 to v0.18.0) read the greeting as a command and panic, so the tests that update from a release fail.

A process now asks for the steps when it joins (`ready <pid> steps`), and the hub answers only one that asks. A released daemon is sent nothing but steps, as before 5c90dcb0bb. If it restarts after steps, it starts on wall time, also as before; no test depends on that. The JavaScript hub in the real-app harness does the same.

Checks:

- On 79636ce31e, five upgrade tests fail and the log shows the CI panic six times. With the fix, four of the five pass. They ran with a 0.18.0 daemon built from main before the greeting (6c96ac840a), not with the released binaries.
- The fifth, TestAnUpdateFromTheReleaseKeepsLiveAgentsAndPutsNewOnesOnTheHostWithDirectLaunch, no longer panics. It then failed once in that run, and once in ten more, with "codex prompted for session ...: this conversation is unavailable". Before 5c90dcb0bb it passed 10 of 10. That is too few runs to tell whether the two are related; it is being traced on s-6keh91.
- A new hub test plays a process of an older release that joins after steps. It fails without the fix.
- An independent read (Sonnet) found no P0 or P1.
