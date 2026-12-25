# A refused reopen leaves the session closed

When you reopen a closed session, attn resumes the conversation it had. If you had meanwhile resumed that conversation in another session, the two collided. attn either refused the reopen or opened both sessions on one conversation. Either way the closed session lost its record of when it was closed, by whom and why, and it counted as open again.

Now attn says no, names the session that holds the conversation, and changes nothing:

```text
spawn reopened session: conversation 79e1… is already open in session 1721…
```

The closed session stays in the list of closed sessions with its reason, and you can reopen it once the other one is closed.

The cause was the order of two steps. attn marked the session as open first and looked for the conversation's holder second. By then there were two holders, and the lookup could find the reopened session itself. Now attn looks first:

```mermaid
flowchart LR
  ask[Reopen] --> check{Can this start?}
  check -- no --> closed[Still closed, with its reason]
  check -- yes --> open[Marked as open, placed on a desktop] --> start[Agent starts]
  start -- the agent fails --> recover[Open, and you can try again in its pane]
```

An agent that starts and then fails is a different case and works as before: its session stays open, so that you can try again there.
