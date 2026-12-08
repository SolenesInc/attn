The phone can now run an ask's shell command, and pressing Run on a command whose shell is still open, on any client, shows that shell instead of running the command again.

- **Run on the phone.** Each shell block in an ask has Run, and while the ask is open it says what running it does ("Runs at once in bash. The agent gets its exit status and duration, and its last lines."). Each run gets a line under the block. Run opens the command's terminal full screen, at the phone's own size, on the machine the block names; the agent hears how it ended, as it does from the desktop.
- **Run again shows the open shell.** The home decides this now, so it holds across the desktop and the phone. A shell that has exited, closed or failed runs the command again as run 2.
- A home that does not send the new command blocks keeps the phone's Copy, as before.

![The block with Run and what running it does](https://land-feed.caketroll.cloud/m/SolenesInc/attn/cbac90edccf62099c7d08d91116923a7c881d608cf185fe5d804138a67a93c70.png)
![Run: the terminal at the phone's size](https://land-feed.caketroll.cloud/m/SolenesInc/attn/148dc3ae4204d09973f45ee946b0fc7af3d372b2e23f5984f47051d55aa71c42.png)
![The run line, back on the ask](https://land-feed.caketroll.cloud/m/SolenesInc/attn/aa9c3bbb3779077f459ef0a76606fdf7ca2ad02cf185237123bff7318a85e526.png)
