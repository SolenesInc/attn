An agent's `attn surface shot` or `press`, and `attn tile shot` or `press`, now works on a tile the person does not see: past the window's edge, folded in a stack, or behind a maximized tile. attn draws the tile unseen until it answers, then stops. The person's scroll, focus and pointer stay where they are.

A tile that still cannot be drawn is refused with its reason: it is on another desktop, the window is hidden, Home or a panel covers the desktop, or it is a terminal (the refusal names `attn terminal read`).

A script's own timed animation waits while its tile is not drawn, so the first picture of a module that builds its rows over time can catch it partway. The next one is further on.

The picture an agent got of a tile past the window's edge, on macOS:

![The board module, past the window's edge](https://land-feed.caketroll.cloud/m/SolenesInc/attn/81f5af4ec51456033d2114066858d7bf580d2884446251c3daec0740af1a278d.png)

The person's window after such a shot, the same pixel for pixel as before it:

![A window that fits one tile](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c9d05850f231717b40c80c2581b354878e16559eb141599bde2df2617624b5dd.png)
