An approval you answered while attn was not running no longer comes back as "needs approval" when attn starts again.

When attn restarts, the agents' terminals have kept running, so an agent may have gone on in the meantime. Since an earlier landing today (3de367cb23), attn waits to update a session until it has read the new part of the agent's transcript, because only the transcript says whether a turn finished or was interrupted. For that short wait attn went on showing the state it had saved. When that state was a pending approval, an app that connected during the wait asked you to approve something that was already settled.

The terminal alone can show that an approval is over. It cannot show how the turn ended. So attn now uses each source for what it knows:

```mermaid
stateDiagram-v2
    saved: Needs approval, as saved
    working: Working
    ended: Idle, finished or interrupted
    saved --> saved: terminal still asks
    saved --> working: terminal shows the agent went on
    working --> ended: transcript read
```

For example, you decline an edit while attn is down. On restart the session shows as working for the moment it takes to read the transcript, and then as interrupted. An approval that is still open stays on screen as before.

A question the agent asked in plain text still keeps its saved state until the transcript is read, because the terminal cannot show whether the agent ended with another question.
