# One Modules setting, and recordings play in a module

**Settings → Experimental** has one switch where it had four. **Modules** now turns on modules, surfaces, the Home desktop, recordings in attn, tile calls and file openers. The switches Surfaces, Video player, and Tile calls and file openers are gone. Modules is still experimental and off until a person turns it on.

They were one feature under four names: a surface, a recording and a tile call each needed a module's screen or a tile that modules draw, so some mixes of the switches gave a feature that did half of what it said.

```mermaid
flowchart LR
  subgraph Before
    M1[Modules] --> S1[Module screens]
    U1[Surfaces] --> S2[Surfaces]
    M1 & U1 --> H1[Home as a desktop]
    V1[Video player] --> P1[A player inside the app]
    M1 & T1[Tile calls and file openers] --> O1[Files open in modules]
  end
  subgraph After
    M2[Modules] --> A2[Module screens, surfaces, Home as a desktop, files open in modules]
    A2 --> P2[Recordings play in the built-in Video module]
  end
```

What a home sees after the update:

| It had on | It gets |
|---|---|
| Modules and Surfaces | the same as before |
| Modules, not Surfaces | surfaces, and Home as a desktop of tiles |
| only Surfaces, Video player or Tile calls | none of them, until Modules is turned on |

The player that was part of the app is gone. A module that attn ships plays MP4, MOV and M4V on the Mac instead, with the same keys and looks. The recording shows a link in an ask to a file on another machine that plays from 0:30, two jumps, the whole window and back. Then `attn open` shows a recording paused at its first frame, a second recording gets a tile of its own, and with Modules off the same link opens in the system's app.

![Recordings in the Video module with only Modules on](https://land-feed.caketroll.cloud/m/SolenesInc/attn/7e136a1734b51802abfa641ef90ca4a98e8e3895df72eac1bda0da6e3760284a.mp4)

On Linux a link still opens the system's app, as WebM does everywhere. **Bots** keeps its own switch, and needs Modules and Chat agents as before.
