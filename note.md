# A test counts the bot's turns before it moves the clock

`TestAFinishedWorkerClosesOnlyAfterItsBotReadTheResultAndComesBackForEachMessage` failed on main because it moved the clock in the middle of a turn of the bot. attn closes a finished worker 15 minutes after the bot's last turn ended. The test took the end of an earlier turn for the end of the one that it had asked for, so the 15 minutes began again after the jump, and the clock never moved again.

The test now waits for each turn that the bot owes: one for the news of the result, one for the reminder, and one for the message. It also reads the bot's message, as a bot does. attn otherwise rings the bot again after 5 minutes, up to three times.
