# A chat whose agent goes silent, or whose switch or go-back is cut short, now ends in a known place

A chat could wait forever. An agent that never answered "open a session" or "stop" left the chat working with no end, a move to another agent app could hang half done, and a restart of attn in the middle of going back lost its place. Now each of these ends by itself, and the chat says what happened.

| What attn waits for | How long | What you see after that |
| --- | --- | --- |
| The agent opens its session | 10 minutes | The agent is ended, the chat says so, and it takes your next message |
| The agent sets an option, stops a run, or ends when told to | 2 minutes each | The same |
| Another agent app takes the chat over | 2 minutes | The chat stays on the app it had and shows why |

A message that the agent never read goes back to your message box, as it does after any other failed start. An agent that had nothing to do and only did not end in time is ended without a failure, and a chat that you had settled stays settled.

A prompt has no limit, because a healthy run can take hours. Opening a session has more time than the rest because an agent can wait there for the user's own MCP servers.

## How it works

Switching, going back, taking in what an agent wrote, and stopping an agent are now *tasks*: work that is stored beside the chat's log, step by step. A restart reads the last stored step and goes on from there. The time at which attn asked an agent for something is stored too, so a restart does not start the wait again. While attn runs, time in which the machine sleeps does not count, because the agent cannot answer then.

```mermaid
sequenceDiagram
    participant You
    participant Chat as Chat log
    participant Task as Go-back task
    You->>Chat: Go back to an earlier message
    Chat->>Task: Store the task
    Task->>Chat: Step stored: files are back
    Note over Task: attn restarts here
    Task->>Chat: Reads the stored step, does not touch the files again
    Task->>Chat: Step stored: the earlier turns are off the branch
    Chat->>You: Your new message runs
```

A step that takes the daemon down with it is tried again five times. After that the task fails for good, and a failed go-back gives your message back to you.

```mermaid
stateDiagram-v2
    [*] --> OnOldApp
    OnOldApp --> Moving: you pick another agent app
    Moving --> OnNewApp: the new app takes over
    Moving --> OnOldApp: 2 minutes pass, or it cannot start
    OnOldApp --> OnOldApp: the chat shows why
```

## Boundaries

- A resting agent still stops after 15 idle minutes, but that time is now stored, so restarts of attn no longer let it run longer.
- The timer that compacts an idle Claude chat stays outside the tasks. It is worked out from the log at each start.
- Picks of an agent app in one chat now go one after the other, so the last of several quick ones has the chat. One that comes in the moment a message starts a chat that is leaving can still be told to pick again.
- Messages that wait while a switch fails stay unsent until you write again.
- A message from attn's inbox that a silent agent never read stays unread, and starts no other agent until you write.
- The 15 idle minutes do count while the machine sleeps, so a resting agent can end right after it wakes.
- Each limit stands well past the slowest healthy case measured, and the measurement is written on its constant in `rust/attn-chats/src/chat/deadlines.rs`. None of them should be met by an agent that works.
