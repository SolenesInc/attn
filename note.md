Two tests that failed now and then on main's Linux CI are fixed. Only test code changed.

- The chat switch test sets its pause before it starts the chat. Claude's model is now settled at the start of the first turn, so the old order could miss the moment.
- `testworld.AwaitTaskDone` waits until no job of the kind is queued or running, as well as for a finished one. Conversation keeping has one job per profile, so an older finished job could end the wait early.
