# A line between two bots shows when the other bot works

When Iris asks Ledger something, Iris's chat has a line that says so. Until now it looked the same whether Ledger worked on the answer or not. Now three small dots hop on Ledger's picture while Ledger works and Iris still waits.

Look at the lower right corner of the pictures. The upper two lines are dark, the lower two light. The first of each pair is one bot, the second is three bots that were asked in one turn:

![The line with one busy bot and with several, dark and light](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d08fda142936576a7f050b3020d4aff08d7ac0ae7539e2bee47d6be314c24dff.png)

| Line | The dots show while |
|---|---|
| One bot | it works, and has neither answered nor put a question to you |
| Several bots | at least one that has not answered works. The dots stand once, on the picture in front, and speak for the group |

A screen reader hears "busy" for the same time. When the dots end, nothing on the line moves.

## Where it is

`exchange.luau` in the built-in `bots` module draws the line, on the computer and on the phone. The home already sends a phone what the script reads, so the phone needed no new code. Two new tests hold that: one draws the line as a phone does, and one has a phone hear the answer while it shows the line.
