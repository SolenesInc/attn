# Bots know what a note from attn is and when to make a routine

Every bot now reads two more sections. "Notes from attn" says that a message in `<attn-note>` is not from the user, and that `NO_REPLY` keeps a result that needs nobody out of the chat. "Routines" says when to make, change or offer a routine, and how to pass on what a run found. Bots with attn's tools and bots on the command line read the same words.

The user approved the wording. A real Claude agent then used it for 50 turns, on Opus and on Sonnet. Asked "Tell me when PR 57 merges", a bot made a check that runs every 30 minutes, removed it when it found the merge, and told the user:

![A bot tells the user that the pull request merged](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c3e3a745b2cf692460b2318f386331aa25be8c941c22ae6533975d9115494d2b.png)

[Recording: the watch on a pull request](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b39821adc549893a88e53d0d9af0632b200d125f7970c54c12b48e1cf1fdb2c4.mp4) · [Recording: a run asks before it sends a mail](https://land-feed.caketroll.cloud/m/SolenesInc/attn/516dcf0ab25cfaa114c552fb69b7ca5955ef0fcc533c6399390813a6344d81d7.mp4)

The bot's page also says "attn could not remove this routine." where its fallback line named the command `routine.remove`.
