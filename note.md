What attn hands an agent in a chat, such as an inbox ring, is now its own entry: one line, "From Builder fix-login · 7:45 AM", instead of a message that looks like yours. A press opens the text the agent was given, and "Open agent" opens where it came from.

A run that attn's input started and that the agent ends with `NO_REPLY` (or no words) shows nothing, opens no turn and rings no phone. It stays in the record: `attn session transcript` shows it. The home settles the outcome `no_reply` once, in the commit that ends the run, so every reader reads the outcome and none compares text. While such a run has said nothing the tile draws no work line, and `ChatState.silent` tells clients so.

A run you continue shows from its start. It may end with `NO_REPLY` only when attn's input started the run it continues.

First step of the bots' routines. The phone core reads the new row; the phone's chat screen will draw it.

![An inbox ring in a chat, the press that opens its text, and a silent run that shows nothing](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f13ac4bd9facc758ace1091247d7d738cfdb3db80f98f99e6e08820c57a4723d.gif)
