A working chat now takes what you type into its current run, instead of holding it until the run ends. Press Ctrl+Return (Command+Return on macOS) to queue words for after the run. The tray marks each waiting message "Steering" or "Queued".

`attn agent msg --steer` and overtime inbox notifications join the run too. Ordinary agent mail still waits. This works for Claude Code, Codex, OpenCode, Pi and agy.

Pi can get a steer twice: when you stop its run, attn repeats that run's steers with your next message, because Pi drops the ones it has not read and does not say which.

![Words waiting to join a run, marked Steering, above words queued for after it](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6ddc3d462b359980937ff11a370a7c492dca5bfe8fc1478c41efeab7b94d9295.png)
