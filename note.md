Each chat now has a permission mode, shown in a chip beside the model: **Accept edits**, **Auto** or **YOLO**. A chat starts on YOLO, which runs every call its agent asks about, and the chip says so. A waiting card can switch its chat to YOLO, which runs the call.

![The permission menu in an agy chat](https://land-feed.caketroll.cloud/m/SolenesInc/attn/1e1b5a6bfb3cb014311c46a05b299482f187949f87f5be56164f527d7c383b0c.png)

![agy in Accept edits wrote a file on its own and waits before a command](https://land-feed.caketroll.cloud/m/SolenesInc/attn/aa0e888efe9e31d3f65bced4fa6e450be25e5a71d56fbf723f1be7bc63395655.png)

Each harness offers the modes it has: agy, Claude Code and Codex all three, OpenCode Accept edits and YOLO, Pi YOLO. In Accept edits, Codex asks only to leave its sandbox, and OpenCode may start only a subagent that asks too. A chat's Claude Code no longer takes its mode from `permissions.defaultMode` in the settings files.

This replaces the stopgap setting `chat_auto_approve_enabled`, which is gone. Calls that wait on a card when attn updates run at once, unless their chat has a mode picked.
