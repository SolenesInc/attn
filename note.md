# An agent's state holds while its command runs, and after a restart

Three cases where attn showed the wrong state for an agent now show the right
one.

- **A command still runs after the turn.** An agent that ends its turn and
  leaves a build or a deploy running now counts as waiting for that command.
  Messages from other agents reach it at once. Its tile still says working, for
  up to 30 minutes.
- **It asked you something while a command runs.** The question shows at once.
  So does a finished turn that only left a dev server running.
- **attn restarts, or the machine reboots.** An agent that waited for you comes
  back as waiting for you. Before, it came back as idle, as if it had asked
  nothing.

## A command that outlives its turn

When a turn ends with a command still running, Claude Code reports twice. First
it says that the turn ended and lists the command. About 20 milliseconds later
it sets its terminal status to "working", with the text "1 shell still
running". attn read the second report as the start of a new turn, and threw
away what it had just learned from the first.

The text tells the two apart. A status about left-over work names it, and a new
turn begins with a "working" status that has no text. attn now reads the first
kind as part of the turn that ended.

```mermaid
sequenceDiagram
    participant C as Claude Code
    participant A as attn
    participant M as judging model
    participant O as another agent
    C->>A: turn ended, 1 command still runs
    A->>M: last message, and what still runs
    C->>A: status "working", "1 shell still running"
    Note over A: before: a new turn, busy<br/>now: part of the turn that ended
    M->>A: waits for its command, asks the user, or is done
    O->>A: message for this agent
    A->>C: now delivered at once
    C->>A: status "working" with no text, a new turn
```

## Who decides what the agent waits for

A small model reads the end of the agent's last message and answers one of
three: waiting for the user, waiting for its own work, or done. For most turns
that waited for their own build or test it said "done", because such a message
reads like a report.

Its instructions now go by the list of what still runs, in this order:

1. The agent asks the user something: waiting for the user, whatever still runs.
2. Work that ends on its own still runs, such as a build, a test or a deploy:
   waiting for that work.
3. Everything else: done. A dev server, or a watch that fires when someone else
   acts, does not count as work.

We put the same turns to Claude Haiku with both versions, two or three times
each. The table counts right answers.

| Turns | Before | Now |
|---|---|---|
| 96 real turns that wait for their own command | 166 of 192 | 281 of 288 |
| 22 older turns that we did not tune on | 59 of 66 | 64 of 66 |
| 9 made-up turns that ask the user while a command runs | 18 of 18 | 27 of 27 |
| 9 made-up turns that are done and leave a server running | 13 of 18 | 26 of 27 |
| Ordinary turns | 67 of 78 | 103 of 117 |

## A question that survives a restart

attn keeps a question as its judgment on the agent's last message. Two things
used to lose it. When the terminal lived on, Claude's own report of being done,
which comes just after the question, counted as newer. When the terminal was
lost, as in a reboot, the agent that attn brought back started with no judgment
at all.

The judgment now goes along in both cases, with the time at which the agent
asked. So the agent keeps its place in the queue, a question you dismissed
stays dismissed, and a reboot does not send your phone a second alert.

## Where it stops

After a restart, an agent that waited for its own command shows as working until
the command ends or Claude reports again, as before.

Agents are still told not to end a turn with a command running, because the
agent looks idle in its terminal while attn can still show it as working.
