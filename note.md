An agent can now point at a scripted tile without pressing: `attn view press --hover x,y` (tools: `view_press({hover})`) moves the tile's pointer with no button down, so a canvas's `onPointer` and `cv:pointer()` hear it, and the next `view shot` shows what the tile shows there. `--at` and `--from/--to` now move the pointer to their point first, as a person's press or drag would, so a press or drag over a canvas reaches `onPointer` too.

Why: in the view bench, sessions wrote working hover with `onPointer`, could not see it react to `view press`, and rewired it into a drag. The person's own pointer, hover and keyboard focus never move; the tile keeps the agent's point only until the person's pointer moves over it. `onHover` and the hover look stay the person's.

Rune moves to fork main e765229d2, which adds `Tx::point_in` and makes `press_in`/`drag_in` move first.

Live on Linux (Xvfb), a latency chart whose canvas names the sample under the pointer:

CLI `--hover`, before and after:
![before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/7a8a57bc292dece070329ff8edb148109a601369feb16a1c0c08ec0f5e131c8b.png)
![after hover](https://land-feed.caketroll.cloud/m/SolenesInc/attn/444cda7aa94af97363f31ba31d532299a7f11de1c26d2908590ccc1e83b34f33.png)

A real Claude Code session through `view_press({hover})` then `view_shot`, before and after:
![before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c81312c547f947a70e31376c40bf17cd7528a4aa9336ab9b7fbfeb8e82e094a3.png)
![after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/46353674da0d3e58df0bc121ea56f300dcf378512ce7c357f7797d8c5bbd3c44.png)
