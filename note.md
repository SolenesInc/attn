# The palette finds what was said

While conversation search is on, the words you type in the palette (Cmd+K, or Ctrl+Shift+K on Linux) also search what you and your agents said. The best three conversations show below the agents and tiles, closed ones included. A last row takes the same search to the Sessions tab. The setting is experimental and off by default. While it is off, the palette is as before.

Here the words match no agent. The highlight waits on the last row while the conversations arrive, then ↑ goes to one of them, and Enter opens it in Sessions at its best match:

![Typing a question in the palette, then opening a found conversation in Sessions](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6f31de204b793529ad690c1428bb7a61e320971ce2324775ed62e51122b4af96.gif)

Agents still show at once, because the message search starts only after a 120 ms pause and arrives later. Something that arrives late must not change what Enter does, so two things hold still:

- **The highlight.** It rests on the first agent or tile that matches, or on the last row when none does. It goes to a conversation only when you move it there.
- **The last row.** The palette always keeps room for three conversations and a note. The cost is empty space when fewer are found.

With an agent that matches by name, Enter still jumps to the agent:

![The palette with one agent by name and three conversations below it](https://land-feed.caketroll.cloud/m/SolenesInc/attn/4fb5f7b351e907a2ca7473d2f430abb2f220cf7e8ab6bcf5d26aec468da91793.png)

The palette and Sessions are never open together, so they share one search:

```mermaid
flowchart LR
  P[Palette, best 3] --> S[One search in the app]
  L[Sessions, pages of 60] --> S
  S -->|after the pause| D[Daemon, saved messages]
  P -->|Enter, same words| L
```

Enter hands the search over, so Sessions opens with the found conversations already on screen. Enter also works before any result has arrived. Opening the palette over Sessions starts a new search instead, so old results never show under new words.

Commands (`>`), snooze, move to desktop and the other questions of the palette never search messages.
