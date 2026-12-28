The tests that play a chat from start to end spend far less time waiting for the disk. Nothing changes in attn itself.

After each step, such a test compares what the chat stored with what it should hold. To do that it copies the chat's storage into a small SQL database. Both that copy and the empty database it starts from were written as if they had to survive a power cut, so every commit waited for the disk. In one test, `text::as_recorded`, 364 of the 370 waits came from the copy and only 6 from the attn daemon under test.

The copy is thrown away when the test ends, so its writes no longer wait. The daemon under test still writes exactly as it does for a person, and every comparison stays.

Five runs of each, taken in turn on one busy machine, before and after:

| Test | Disk syncs | Seconds |
|---|---|---|
| `text::as_recorded` | 370 → 6 | 1.1–8.7 → 0.7–1.6 |
| `text::with_a_new_daemon_after_each_step` | 462 → 6 | 1.8–2.7 → 1.2–1.6 |
| `dies_with_a_prompt_owed::pi` | about 448 → 6 | 1.1–3.1 → 0.6–0.9 |
