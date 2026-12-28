# Going back in a chat keeps every branch

Today, going back to an earlier message sets the later turns aside, and one swap can bring them back. A chat that is kept in a session now keeps every version instead. You can read any branch, and go on from any earlier message, as often as you like. The turns you leave stay where they are.

**No screen shows this yet.** It works only when the daemon starts with `ATTN_CHATS_IN_SESSIONS=1`, which is off by default. Without it, going back works as before. The screens of the later slices of plot s-2rgk7z use what the daemon offers here.

A chat is a tree of *places*. A place is a message of yours that started a run, with everything up to the next such message. Take a chat with "first" and "second", where you then send "another way" from "first":

```mermaid
flowchart LR
  A["first"] --> B["second (left, still readable)"]
  A --> C["another way (the chat is here)"]
  B -. "send from here to go on" .-> D["a next message"]
```

## The agent follows

Each branch goes on in a session of its own agent, so the agent remembers that branch and not the others. An agent that cannot do this refuses with a reason, and the chat stays where it was.

```mermaid
sequenceDiagram
  participant You as App or phone
  participant Daemon
  participant Agent
  You->>Daemon: send "another way" from the place "first"
  Daemon->>Daemon: copy the files as they are now
  Daemon->>Agent: branch the session after "first"
  Agent-->>Daemon: a new session, or a refusal
  Daemon->>Agent: "another way"
```

## The files

attn copies the checkout's files the first time the chat moves on from a place. Going on from that place later can take the files back too, and the daemon can say beforehand which files would change, with the diff of each. A place keeps no copy when attn cannot know that the files are its own, for example when another agent works in the same folder. Going back to it then leaves the files alone.

A diff over 10,000 lines or 3 MB is reported as too long to show. The app's file view opens 10,000 lines in about 0.3 s and 25,000 in about 1.3 s, and coloring the code is most of that.

## Older phones and apps

One that does not know branches can still read such a chat and write in it. When it tries to go back, it is told: "This chat keeps every branch now. Update attn on this device to go back to an earlier message."
