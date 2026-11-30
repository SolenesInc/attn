A Sigma chat's stop now gives the person's waiting words back to the composer on a Sigma server from before de69dbb too. attn reuses such a server when it is already running, and its interrupted row names no stop, so since 81ef9f3f5 those words were lost. `chat_result` answers `chat_stop` with the words again, and the tile gives them back once, from the answer or the row that names the stop, whichever comes first.

Trade-off: on an old server whose answer is also lost the words are still lost, as before 81ef9f3f5 (noted in docs/internal/harnesses/sigma.md).

![After Escape on Sigma d02312b: the queued words are back in the composer](https://land-feed.caketroll.cloud/m/SolenesInc/attn/4f567d4db417f75d3e7e14147fcf502f627a1219ee075f4cbd88172cfbc64529.png)
