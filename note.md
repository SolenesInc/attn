# The first five product map cards now read as connected English

The cards for inbox, palette, sidebar, desktops and harnesses were clipped notes. A reader had to work out how the facts in a bullet belonged together. Gemini 4 Neon rewrote them as a copywriter, and also rewrote the one-line description of every feature in the index.

One bullet of the inbox card, before and after:

```diff
- a new item, a ring that ended unread (3 tries, 5 minutes apart), a prompt that became safe to type into, or overtime (a turn past 20 minutes).
+ attn sends a ring when a new item arrives, when an earlier ring ends unread (3 tries, 5 minutes apart), when a prompt becomes safe to type into, or when an agent run goes into overtime (past 20 minutes).
```

- Two independent readers compared the new text with the old one, statement by statement, and with the code. Their corrections are in.
- Facts that the old text had wrong are fixed: overtime belongs to an agent run, all profiles share one flow, and bots come first in the palette's agent list while they are on.
- The rules for a card now ask for full sentences, so that the cards for the other features start that way.

No check changed. `scripts/check-agent-docs` passes, and the product map page renders from the new text.
