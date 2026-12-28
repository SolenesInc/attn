# A chat survives a failed stop, a crash and a restart without getting stuck

A chat whose agent attn could not stop used to stay stuck until the daemon restarted. Now the failed stop ends, and the chat takes the next message. A daemon restart in the middle of a run goes on where the last one stopped reading. When attn itself fails a run, the chat shows it as failed, keeps the messages that waited, and sends them together with the next one.

## How it works now

Before, one loop per chat followed the agent for as long as it lived, and a handful of flags remembered what the loop had been doing. A crash between two flags left a chat that nobody drove.

Now each piece of that work is a small task, stored in the chat's own session file: read what is new from the agent, start an agent, stop an agent. The daemon that comes after a crash finds the stored task and finishes it.

```mermaid
stateDiagram-v2
    [*] --> Waiting
    Waiting --> Reading: the agent wrote, or a message came
    Reading --> Waiting: stored in one commit with the place read up to
    Reading --> Reading: the daemon died, so the next one does the step again
    Reading --> Failed: five attempts died, or attn could not go on
    Failed --> Starting: the next message
    Starting --> Waiting
```

While a chat waits, no task is alive and no timer runs.

**An example.** An agent writes a line that takes the daemon down each time it is read. The first four restarts try the step again. After the fifth, the run ends as failed, attn stops that agent, and a message that was waiting stays there. Other chats go on, and so does this one with the next message.

## One rule for what a chat shows

Several parts of the daemon tell a chat's state: the step that read the agent, a stop that the host refused, a start that failed. Each spoke from what it had seen, so a late one could show "running" over a failure. Now nobody tells a state from an older log than the last one told.

Two exceptions are left:

- A chat that pauses because its log cannot be read has no place in the log to name. Reading it would open a broken file again with nobody asking.
- When an agent ends just as its host refuses to stop it, a message that waited can be shown as failed although the next agent could have taken it. Sending it again works.

## When the program that runs the agents crashes

Its connections close a moment before its process is gone. attn could ask in that moment, find the process alive, and take the broken connection for a failure of its own. A chat's work now treats an error as final, so the run would have ended as failed. attn now waits for the process to end, sees that it crashed, and tells the chat so. The chat then says what was interrupted and goes on.

## What it costs

An idle chat costs nothing: in 60 seconds the thread that keeps the chats never ran, with the chats open and after they closed. A message costs a bit more, because each step is now stored before the next one:

| Per message, release build, 3 × 40 messages to mock agents | Before | After |
| --- | --- | --- |
| Claude Code: CPU of the daemon | 10.5 ms | 12.0 ms |
| Claude Code: written to disk | 342 KB | 503 KB |
| Codex: CPU of the daemon | 9.8 ms | 11.0 ms |
| Codex: written to disk | 290 KB | 437 KB |

Long streamed replies were not measured.

## Still to come

Switching harness, going back, compaction and the timer that stops an idle agent still work the old way. The next change turns them into tasks too. Until then, going back in an idle chat whose host refuses to stop the agent stays waiting and shows no failure.
