An agent can now picture and press a tile you do not see while attn's window sits idle, and it gets its answer in a fraction of a second. Until now such a request often waited until something else made the window draw, such as a moving pointer. If nothing did within 10 seconds, the agent read "the attn app did not answer within 10s".

attn draws no frame while nothing changes, which keeps it quiet all day. A picture of a hidden tile needs a few frames, so each step has to ask for the next one, and three steps did not:

- The app has to know that a frame has drawn the hidden tile before it takes the picture. It asked in a way that an idle window does not draw for. The hidden tile now carries a mark that reports the frame that drew it.
- A module's screen learned how big it is only when the window next woke. It now learns that in the frame that lays it out.
- Taking the hidden tile down again played a fade that nobody could see. It now goes in one frame.

```mermaid
sequenceDiagram
    participant A as Agent
    participant W as Idle window
    participant T as Hidden tile
    A->>W: picture this tile
    W->>T: draw it, unseen, with a mark
    T-->>W: the mark: a frame drew it
    W->>A: the picture
    W->>T: take it down
    Note over W: no more frames
```

The same hidden tile, asked for after at least 8 seconds with no input:

| | Before, Linux | Now, Linux | Now, Mac in a VM |
| --- | --- | --- | --- |
| Pictures answered | 2 of 3 | 10 of 10 | 10 of 10 |
| Presses answered | 0 of 3 | 10 of 10 | 10 of 10 |
| Slowest answer | none within 10 s | 338 ms | 205 ms |
| Frames for a picture | 9 | 3 or 4 | 3 |
| Frames for a press | never answered | 4 | 3 |
| Frames in the 60 s after | 0 | 0 | 0 |

The window looks the same before, during and after: 80 screen captures taken while an agent pictured and pressed the hidden tile are identical to the pixel.

The app's test harness hid the problem, because it drew frames that a real idle window does not. It now draws only when something asks the window to.
