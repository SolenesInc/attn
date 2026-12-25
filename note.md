# An agent can no longer press attn's own controls inside a module's tile

Agents can press inside a module's tile to try out the screen they are building, with `attn surface press` or `attn tile press`. attn also draws controls of its own in that tile. One is the notice above the screen whose **Start** button runs the module's programs. Another is an ask that the module shows, with its answers and commands. An agent's press on those counted as yours. So an agent could start programs that only you may start, answer a question meant for you, or run a command from it.

Such a press is now refused, and the agent is told why:

```
$ attn surface press board/board --at 640,22
nothing was pressed: attn itself draws what is at these coordinates, and a press there would count as the user's own. Only the user can press it
```

The same goes for a hover and for either end of a drag, and for a tile that is out of view or in its own window. Your own clicks and keys work as before, and so does an agent's press on what the module drew.

```mermaid
flowchart TD
  P["Agent presses a point in the tile"] --> Q{"Who drew what is there?"}
  Q -->|"the module's script or a surface"| S["Pressed, as before"]
  Q -->|"attn: programs notice, ask, card of a failed script"| R["Refused, with the reason"]
```

There is no list of protected buttons. attn marks the area that the module's script draws, and marks every part of its own that it puts inside that area. A press goes through only where the script drew everything under the point. A control that attn adds around the screen later is therefore refused from the start.

An agent also can no longer press **Reload** or **Restart** on the card of a failed or stopped screen, or the buttons of the notices about a script's problem.

This does not change what a module's own button may do when an agent presses it. That still runs as if you had pressed it.
