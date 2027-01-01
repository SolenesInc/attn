Nothing changes in the app. Two tests of messages between bots no longer fail now and then.

When a bot writes to another bot during a turn, its own chat shows a line such as "Asked Atlas" once that turn ends. The tests let the stand-in agent answer, waited until attn had no work left, and read the chat. But attn can also have no work because the answer has not reached it yet. On a busy machine the tests read the chat in that moment, before the turn had ended, and the line was missing.

The tests now wait until the chat shows the line, and then check all lines exactly as before.
