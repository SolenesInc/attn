Main is green again for two tests of bots. Nothing changes in the app.

Two tests still expected what attn did before two decisions of 28 December:

- **A routine lists the times it skipped.** When a routine's next time comes while its last run still works, attn skips that time and lists it as "Skipped". That line is the newest in the list. The test waited for the newest line to say how the run ended, and a skipped time never says that, so it waited until it gave up. It now looks at the newest run that started, and checks the whole list: the skipped time, the run that was stopped, and the run that hit a usage limit.
- **A bot's chat has no branches.** One test still went back to an earlier message in a bot's own chat, which attn now refuses. The test is gone. What it guarded was a message that a bot sends while it is not working, and only a bot's own chat gets those. Another test covers the refusal.

The repaired routine test passed on the code from just before the last two landings on main. On top of those two, the landing gate is its first run.
