# A module can draw the "?" of a bot's question in pink

attn marks an open question with a round "?". For an agent's question it has the accent colour, and for a bot's question it is pink, the colour of a bot that waits for you. A module could draw only the first. Now it says `bot = true` on `ui.askMark` and gets the pink one.

![The mark as before, then in pink, then in pink with a count, in dark and in light](https://land-feed.caketroll.cloud/m/SolenesInc/attn/3891ff7d07b44fbd77850d8f3b76d837b53ffe6d40a7d8b8075f586aa38d6e8b.png)

The colour is the theme's own for "waits for you", so it follows every colour scheme. Without `bot` nothing changes.

The Workers tab on a bot's page uses it next, for a worker that has a question.
