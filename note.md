The Machines tile (behind `machines_enabled`, off by default) now lists the chosen machine's processes under its vitals line, grouped by the agent, terminal or attn that started them, with each group's totals. Typing filters at once, and every keystroke asks the machine again; an older answer is dropped. ⌘⌫ (Ctrl+Shift+Backspace on Linux) sends the chosen process TERM, then KILL on a second press, by pid and start time; ⌥S sorts by memory or CPU; ↩ goes to the owning agent. Fields and web pages keep both chords, so they still edit text there.

On macOS, a process the daemon cannot read now reports no CPU or memory instead of zeros; the tile and `attn machine ps` show "—".

Live on Linux: type part of a build's name, see it under its session, TERM (ignored by the build), then KILL.

![C41 drive on Linux](https://land-feed.caketroll.cloud/m/SolenesInc/attn/779b19f0a80c963405150b4b4f33a70e6345542cb0d1b2fad526c5851d4c6a6e.mp4)
