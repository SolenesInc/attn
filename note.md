Three daemon wire tests no longer race ahead of tasks woken by a stepped timer on busy machines.

When the test harness advances the stepped clock, settling waits for active clock holds, not for tasks that a channel-based timer just woke up. On a busy runner, two groups of tests moved to their next step before the woken task ran:

- The bot-skills tests advanced past the quiet window before the file watcher finished running its change callback and arming the `bot-skills-quiet` timer, so the second skill card never appeared. Each watched edit now waits for a fresh `bot-skills-quiet` arming before advancing past the quiet period.
- Two go-back timeout tests released the `chat-agent-stopping` pause right after advancing past the end tripwire, allowing the agent to exit cleanly before the chat loop handled the fired deadline. Both tests now wait until the timeout failure is observed before releasing the pause.

This is a tests-only change; daemon behavior and the stepped clock are unchanged.
