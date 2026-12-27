Desktop sounds now have an ordinary switch: **Settings → Attention queue → Sounds → Desktop audio**. Before, the switch sat under Experimental, away from the pack, volume and per-event choices it controls. Sounds stay off by default. If you had already turned them on, they stay on, because the stored setting is the same one.

While the switch is off, everything under it stays visible but dimmed, and takes no press, Test included. You can see what you would get before you turn it on:

![Sounds with Desktop audio off](https://land-feed.caketroll.cloud/m/SolenesInc/attn/574754cc538c3598ce448a0e8e594007915f25b3690965f80bc8aaecaa635984.png)

Turning it on wakes the rest of the section:

![Sounds with Desktop audio on](https://land-feed.caketroll.cloud/m/SolenesInc/attn/4b97ef0b29d5283c8acc7790d6fd8dab9ae71680e39cfd0f2bdf13984bced520.png)

On Linux, attn plays sounds through `pw-play` (PipeWire) or `paplay` (PulseAudio). When a computer has neither, sounds used to fail silently. The page now says so beside the switch, and looks again each time you open it:

![The line shown on Linux without a sound player](https://land-feed.caketroll.cloud/m/SolenesInc/attn/59590129203dce37a0b05f5aa4c0d6546079b8444406458faefba9fa92e3d5bb.png)

The words now also say two things precisely. Only a Mac goes silent while its screen is locked, because attn cannot tell on Linux. And the sound for finished automations plays for runs in the automations queue, not for every automation.

The guide's queue page has a new Sounds section with each event, when it plays and its default.

Playback was checked on Linux with a stand-in player that logs what it is asked to play. Nobody has listened to this build on a Mac yet.
