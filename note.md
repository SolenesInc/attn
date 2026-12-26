# The launcher puts harnesses beside projects, and starts CLIs or chats

The launcher (⌘N, or an empty desktop) now has two sides. Pick who runs on the
left and where on the right. While chats are on, a switch above the harnesses
(⌥C) goes between CLIs and chats, and each keeps its own pick. In a chat you
pick the harness itself; there is no "Chat" entry among the harnesses any more.

Look at the left side: the switch, the harnesses with their number keys, and YOLO.

![The launcher opening on CLIs](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6811a5e6a75cbf9b7ab0a2d4bbd8e20ae78636baed76055bfd7e686c6edaddac.png)

![The launcher opening on chats](https://land-feed.caketroll.cloud/m/SolenesInc/attn/846dff339da6893f05038bd9f1fd8e261df45268e8b170b51ffcf1088e43b840.png)

**Launcher starts** in Settings → Chat says which one it opens on, or leaves only one.

![The setting](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d573b00b69bd6baa4ec16d3620a1cbeb3352d54478cac2b884ef0316220e67a9.png)

## YOLO now counts for chats

Before, a chat always started on YOLO, whatever the switch said. Now a chat
started from the launcher runs on YOLO with the switch on, and on Accept edits
with it off. A chat that something else starts, such as a delegation or an
automation, says nothing about YOLO and stays on it. The choice applies until
the chat first runs. After that, only a pick inside the chat changes its mode.

```mermaid
flowchart LR
  L[Launcher] -->|YOLO on| Y[Chat on YOLO]
  L -->|YOLO off| A[Chat on Accept edits]
  D[Delegation or automation] -->|says nothing| Y
  A -->|pick in the chat| Y
  Y -->|pick in the chat| A
```

## A chat that failed to start can change harness

Say a Codex chat fails because its program is broken. Change… opens the launcher
on that chat's side, and you can pick Claude Code. The daemon now hands the chat
to Claude Code, because Codex never ran in it. Without that, the retry would
have reported success and no agent would have run.
