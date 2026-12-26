An agent can now press anything in a module's screen that you can press, and the press does the same thing.

A module draws its own screen in an attn tile. Agents press in that screen with `attn surface press` or `attn tile press`. Until now attn refused many of those presses. It refused 28 of its own commands, such as settling an agent or refreshing pull requests. It also refused every part that attn itself draws in the tile, such as Start in the notice about a changed program, or a question for you. An agent that built a module could not try most of its buttons.

```mermaid
flowchart LR
  A[Agent's press] --> P[The part under the point]
  Y[Your click] --> P
  P --> C[attn's command, the module's command, Start, or an answer to an ask]
  C --> D{Edited module approving a pull request?}
  D -- yes --> Q[attn asks you first]
  D -- no --> R[It runs]
```

This also means that an agent can answer an ask that a module shows. That was the decision: no exceptions.

Two limits stay, and neither depends on who pressed. When a module that someone edited approves a pull request, attn still asks you first. A command that would open or move something in your window is still refused in a screen that nobody sees.

Here an agent pressed Refresh in a small test module. The line under the buttons is the result, `pr.refresh: ok`. The agent then pressed Start at the top, which started the program, and Yes, which answered the ask:

![An agent pressed Refresh in a module's screen](https://land-feed.caketroll.cloud/m/SolenesInc/attn/5c294e5e47e4a8ac5f98d835cfb0f000084307e575db47598d72c40b087fec6b.png)

And here is the same module after a person clicked the same four parts. The program runs, the ask is answered, and nobody is waiting:

![The same module after a person's clicks](https://land-feed.caketroll.cloud/m/SolenesInc/attn/07db613b2729ddef3b5728c798ba76ff6a17ba94e062b5fe7f294bb2bb02ff36.png)
