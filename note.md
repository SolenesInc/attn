# Chat approval tests wait for the agent to finish

`TestOnlySessionOrAlwaysOnACardMakesARuleAndRevokingItBringsTheCardBack` hung in CI. It sent the next message while the agent's last turn was still ending, so attn added the message to that turn, as it should, and the test waited for a new one that never came.

The tests now send the next message once the chat shows as idle. Slowing the end of a turn by 300 ms made 4 of the 19 tests that share this step hang, also before today's chat changes. All 19 pass with the same delay now.
