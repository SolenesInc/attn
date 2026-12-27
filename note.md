# A bot's worker runs on without its tile

A **worker** is an agent that a bot started, or that one of its workers started. Until now, closing its tile ended it. A bot's longer work should not depend on a tile that somebody closes, so the tile is now only a view.

```mermaid
stateDiagram-v2
  direction LR
  shown: Works, with a tile
  unseen: Works, without a tile
  [*] --> shown: the bot starts it
  shown --> unseen: close its tile or its desktop
  unseen --> shown: show the session
  unseen --> unseen: daemon restart, reboot
```

| | Before | Now |
|---|---|---|
| Close a worker's tile, or its desktop | The worker ends | The tile goes, the worker works on |
| Show it again | A closed session had to be resumed | Its own terminal or chat, beside the bot's chat |
| The machine reboots | The worker came back in a new tile | It comes back without one |

A user still finds and stops a worker from the app: the sessions list (Ctrl+Alt+L) names it as "hidden" and opens it, and **Close session** in its row menu ends it. The clip closes the tile, finds the worker in the list, opens it with its terminal intact, and stops it.

![Closing a worker's tile, finding it in the sessions list, opening it and stopping it](https://land-feed.caketroll.cloud/m/SolenesInc/attn/90fff9470eaaa11c46dfef88d362f0fe3af5d7b47cdd055e90075e6f6c19c131.mp4)

Agents that no bot started behave as before. A worker still *starts* in a tile: starting without one is the next landing, which had to wait until a person can open a worker and close it back.

How it works: the terminal stays bound to its session in `terminal_bindings` when the tile goes. A start of an open worker that has no tile binds the new terminal the same way and places nothing (`LaunchPlacement.off_desktop`).
