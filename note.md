When an agent asks you something through a form it opened from a file, it now learns which button you pressed. Before, a form with **Save draft** and **Publish** sent the agent only what you had typed, so both buttons looked the same to it.

This is the form an agent opened from a file:

![A form with a title field and the buttons Save draft and Publish](https://land-feed.caketroll.cloud/m/SolenesInc/attn/597764d5641829e1c6bf2e969311c18c496e5a74dbff803ca43d5c994090ce5c.png)

With the title "Trip to Rome", the agent's inbox now gets one of these:

```text
The user submitted "Review a post":        The user submitted "Review a post":
Action: "save" (node "draft")              Action: "publish" (node "send")
- title = "Trip to Rome"                   - title = "Trip to Rome"
```

The action is the name the agent gave the button's press. The node is the button's own id, which tells two buttons apart when they share an action. An agent that reads the reply later finds the same two facts beside the typed values:

```json
{"action": "publish", "node_id": "send", "values": {"title": "Trip to Rome"}}
```

```mermaid
flowchart LR
  D[Button in the desktop app] --> A[attn daemon]
  P[Button on the phone] --> A
  A -->|the form came from a file| I["agent's inbox and surface read:<br/>action, node, typed values"]
  A -->|a script keeps the form live, or a module owns it| S["a command call to that program,<br/>as before"]
```

The daemon already knew the button. It dropped it whenever the reply also carried typed values. It now keeps it on every reply to a session: forms, step-by-step reviews, lone buttons and choices. A form linked from an ask works the same way. Forms that a running script or a module owns already received the button with each call, and they have not changed.
