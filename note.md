# A bot's message leaves no extra line in OpenCode and Pi chats

A bot sends you a message with a tool named `say`. The chat shows the message and hides the call. In OpenCode and Pi chats a line for a script stayed behind, above each message. It is gone.

The two agents called attn's tools from a small script. The chat could hide `say`, but not the script around it. Now the agent calls `say` on its own, so there is no script to show.

```mermaid
flowchart LR
  subgraph before [Before]
    direction LR
    A1[Agent] --> S1["Script: a line in the chat"] --> M1["say: hidden"]
  end
  subgraph after [Now]
    direction LR
    A2[Agent] --> M2["say: hidden"]
  end
```

**OpenCode** can take a server's tools out of its scripts, but only all of them, and only for a server in its configuration. So attn now puts its server there, as it already did for OpenCode in a terminal. In Accept edits, OpenCode's question before an acting call now names the tool, `attn_do`, where it used to name only the script. Tools of your plugins still run from scripts.

**Pi** can do this for one tool. `say` is on its own there, and Pi calls attn's other tools from scripts as before.

A chat that was open before the update gets the change when its agent next starts. attn starts it again when it is idle.

This was tried with the real OpenCode 2.4.5 and Pi 1.3.0 and a stand-in for the model. It corrects a line in the note of d51cd9a, which said that both agents report only the script. Pi also reports each call within it.
