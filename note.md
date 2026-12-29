# A tile whose machine is away is dimmed, and its strip is filled

When attn loses the link to another machine, a terminal there keeps its last screen, and so does a module's tile that works on that machine's files. They looked alive, and only a small grey line at the bottom said otherwise.

Now the content of such a tile is dimmed, and the line that says why is filled with attn's warning color. The words are the same as before. The tile's header stays at full strength.

Both tiles here belong to a machine that cannot be reached. Look at the bar at the bottom of each, and at the dimmed text above it:

![A dimmed terminal and a dimmed table, each with a filled bar that says ai-sandbox unreachable](https://land-feed.caketroll.cloud/m/SolenesInc/attn/7968848a4403ed307261ec38b64582b8c6a452d778fe72733f8643173ae4e31d.png)

A machine that has only been silent for a few seconds still gets what you type. Its tiles are not dimmed for it and keep the quiet grey line, so a short stall does not flash a bright bar. The table on the right is only a little faded here, as any tile without the focus is:

![The same tiles, the terminal at full strength, each with a grey line that says ai-sandbox not responding](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6b15a237279e78470dd7b2715624fa7c3809b50b31e3c57c1dfab5168dd37e4d.png)

One question decides both the dimming and the bar, for terminals and modules alike: does anything that you do in this tile still arrive?

| The link to the machine | Content | Line at the bottom |
| --- | --- | --- |
| Connected | bright | none |
| Not responding | bright | grey |
| Connecting or unreachable | dimmed | filled |

A tile without the focus is normally dimmed a little too. While its machine is away it gets only this dimming, not both, so its text stays readable. While you arrange tiles, the tiles around the one you move are still dimmed as a whole, with their bars.
