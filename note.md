Three tests that count arrivals at a pause point no longer lose one.

`PassesOf` tells a test each time the daemon passes a point, and keeps one pass the test has not read. A test that read twice for two passes hung when both came first: `TestWhatAttnHandedAnAgentThatDiedBeforeReadingIt…` held CI run 51084255250 for 20 minutes. `EveryPassOf` keeps every pass, and fails the test with the point's name when 64 are unread.

- **The hung test** also raced attn. When an agent dies before it reads its messages, they go back to unread and attn rings the agent for its inbox by itself. The test pressed Continue and failed when the ring came first. It now waits for the ring. `TestAnIdleChatWhoseHarnessHostDiesAsItsNextWordsArriveEndsThemUnreadAndContinueSendsThem` still covers Continue for the user's own words.
- **The manual view reload test** could hang the same way.
- **The deleted profile test** counted reloads on a channel that never held more than one, so it could not fail. It can now: without the deletion it reports two reloads.

Checked: each hang reproduced with both arrivals first, then gone. The tests pass under `-race`, 40, 32 and 20 runs. An independent reader found no open P0 or P1. No product code changed.
