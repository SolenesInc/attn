Main is green again for the failed-reopen test. Nothing changes for people using attn: only the test's setup changed.

Reopening a closed session can go wrong at two points, and they end differently on purpose:

| When it goes wrong | Example | The session afterwards |
|---|---|---|
| Before the start, while attn checks that it can start at all | another session holds the conversation, or a chat with no conversation names an agent that is not available | stays closed, with its original close time and reason |
| During the start | chats are turned off, so the chat's process cannot run | open and recoverable, so a second reopen tries again |

The first row became true for every such refusal in a4abbed8c7. The test covers the second row, but its chat had no saved conversation, so it was now stopped at the first. It has one now, and reaches the failed start again.
