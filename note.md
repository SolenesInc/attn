Two tests of closed chat workers no longer fail when the machine is busy. attn itself did not change.

A bot's chat worker keeps its log for 30 days after it closes. Then attn deletes the log, the chat's folder and its saved file states. If the worker's program still runs at that moment, attn first lets it end and deletes the folder after that.

The tests move 30 days in some milliseconds. On a busy machine the program had not ended yet, so the test looked for the deletion too early:

| Step | Before | Now |
|---|---|---|
| Close the worker | goes on at once | waits until its program has ended |
| Move the clock 29 days | goes on at once | waits until the bot's own program, which rests by then, has ended too |
| Ask that the folder is gone | failed if the program was slow | holds |

With the end of each program held back by 1.5 seconds, both tests failed every time before (4 of 4) and pass now (10 of 10).
