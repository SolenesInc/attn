When an agent fills in and sends a form for you, the message now says which agent did it.

An agent can open a small form beside its chat, and another agent can click in that form with `attn surface press`. The click has always worked like yours, but the message that followed said "The user submitted ...", so the agent that asked could take another agent's choice for your word. The click still works the same. Only the name is new:

```text
The user submitted "Pick a color" (sf-6q9cgg):
Action: "submit" (node "f")
- ink = "Teal"
- note = "by hand"

Agent other submitted "Pick a color" (sf-6q9cgg):
Action: "submit" (node "f")
- ink = "Ochre"
- note = "by handxy"
```

A script that keeps such a form open and answers each click reads the name too. The line it gets has `"agent": "Agent other"`, and no `agent` when a person clicked.

The name travels with the click, so nothing has to remember who clicked what:

```mermaid
sequenceDiagram
    participant A as Agent "other"
    participant D as Daemon
    participant W as App window
    participant O as Agent that opened the form
    A->>D: press Send in the form
    D->>W: press here, by "Agent other"
    W->>W: runs the click as it runs a person's
    W->>D: submit these values, by "Agent other"
    D->>O: Agent other submitted "Pick a color" ...
```

An agent's click also leaves your keyboard alone now. Before, an agent that clicked a text field, or a button that jumps to one, moved your typing there. In this picture the person was typing the note when the agent picked Ochre and pressed Send. The last two letters, typed after the agent's first click, still went into the note:

![The form after an agent picked Ochre while the person typed in the note](https://land-feed.caketroll.cloud/m/SolenesInc/attn/129e247d124f6a7e4174da475593739861c26f871c8494a9b669f4e2a835ef7d.png)

One case is not covered: when an agent's click opens a menu or a pop-up that you can dismiss, that still takes your keys until it closes. Escape closes it.
