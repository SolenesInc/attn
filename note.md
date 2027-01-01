With Queue v2 on, an agent's tile shows its open asks in place of its terminal or chat. Going from one to the other now fades: the old page goes dark first, then the new one comes up. The tile, its title and its border stay where they are, and nothing shakes at the end.

Watch the last moments of each change. This is the real Mac window at true speed: ask to terminal, back, on to the second ask, back, then an answer chosen and sent.

![Fade through in the app](https://land-feed.caketroll.cloud/m/SolenesInc/attn/67bc615590b9ff96f059096ac29d9a83814f817cbd3cb408bda3d46df326a3ef.gif)

Before, the tile looked finished and then moved again:

![Before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a552fd04138db25f4e4a0caf77ba90fc0629bc404a529537eeb3fa500fcd2905.gif)

**Why it shook.** The window drew its tiles in one place of its view tree while an ask was up, and in another while none was. So each change looked like a new tile, and the whole tile played its entrance: it grew past its size and came back. Now the tiles keep their place, and only the page inside changes.

```mermaid
sequenceDiagram
    participant U as You
    participant T as Tile
    participant P as Terminal
    U->>T: press the ask on the track
    T->>T: terminal fades out, 90 ms
    T->>T: from 80 ms, the ask fades in, 180 ms
    T->>P: let go at 270 ms
```

**The terminal.** An ask used to drop the terminal the moment it came up, which left a blank frame. The terminal now stays until it has faded out, and is then let go as before. So an agent that prints behind an ask still costs the app nothing. An app at rest behind an ask ran 63.1 million instructions in 30 seconds before, and 62.3 million now.

The change looks the same whoever makes it: a press or a key on the track, Send, a dismissal, or an ask that closes elsewhere. With Reduce Motion on it is a plain fade. With Queue v2 off nothing changes.

**Tests on a Mac.** The second commit repairs 23 app tests that failed on every Mac. They had landed from Linux since the last finished macOS run. 17 looked for a menu that a Mac host leaves to the system, and 6 asked for a video before the test had one to give. Only test code changed there, and the gate's list of Mac-only tests that it leaves out when a Mac acts as Linux now names the module video tests.
