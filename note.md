Running an ask's command block now runs it at once on the machine the block names, and the asking agent hears how it ended without the user typing "I ran it".

- **Run** (was Open in terminal) types the block in a shell attn opens there and presses Enter. The sheet shows, before you press it, which shell runs it and what the agent gets. Each run's outcome shows under the block once it ends.
- The agent gets one inbox notice per run, at the end of the whole typed line: the exit status of the line's last statement, how long it ran, and the redacted last lines when the block says `report=tail`. It also hears when the shell's own parser refused the block. The answer lists every run.
- A block may name `shell=bash|zsh|fish`, which runs it in that shell instead of the login shell. Any other word is refused when the ask opens.
- Limits: a block of several lines runs only in a shell with bracketed paste. In bash, a line that only a subshell runs reports about 0 s and no last lines. A run shows under its block only once it ends.

![Run, then the outcome under the block](https://land-feed.caketroll.cloud/m/SolenesInc/attn/966ded8157e25ed7cd2208317abdd13e16661dc6a5520be0862bb120a9865c5c.png)
![A block zsh refused](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d4572e1c1d82b7c3a0c329d26c6f59883315a511dbf3f0050b9cf6157bef91c2.png)
![Run on a fixed build](https://land-feed.caketroll.cloud/m/SolenesInc/attn/dfe8e792e0101d107e33ca445c171e604e7341dd5f674caaad31c7c13a9d7605.png)
