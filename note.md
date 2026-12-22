A Claude chat now shows what it still runs in the background.

Before, the card above the composer went away when Claude's turn ended, even with test runs or subagents still going, and the session read idle. The chat looked finished.

- **In the chat:** the card stays and says "Running in the background". One task shows with its start time. Several show as a count with the newest, and pressing the card or ⌘⌥⇧C lists them all. While Claude works again, a second row says "2 in the background".
- **In the Sessions list:** the chat counts as working, by the rule terminals already follow: attn reads it as waiting on you when it judges that Claude asked something, and as idle after 30 minutes with no news.
- Start times are clock times, not running timers, so a chat that waits draws nothing.

Only Claude chats report this list. Chats over ACP look as before.

![Two commands run after the turn ended](https://land-feed.caketroll.cloud/m/SolenesInc/attn/66b439f84ac298c96c3ef2aa33ec8c58b090e21132117d928a019a6878526320.png)

![The list, open](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a846fbe83dfb548265dfc7d9229c6b7629220b7f1ec9b7e8e4f96ef67dd0b2f3.png)
