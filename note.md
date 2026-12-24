On the Mac, a link to a recording now plays inside attn. Before, it opened QuickTime or another app. This is behind the setting `video_player_enabled`, which is off by default. With it off, on Linux, or for a WebM file, a video still opens in the system's app.

From an ask, the recording plays in the ask's side panel, next to the question it belongs to. This link ends in `#t=450`, so it starts at 7:30:

![An ask's recording starts at 7:30 in the side panel](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6f91479da3a2e66ccb8c7c185153d11c7b84284e0badee9c8189ba301067c83a.mp4)

From a document, a chat, a terminal or a seed, it opens in a tile of its own beside the link:

![A recording plays in a tile](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ec04c3cd99874baa9601664902c418190679b95df32df9b4838d99e2a0dd8dc3.mp4)

In full screen, the controls lie over the foot of the picture and go away while it plays:

![Full screen, then Escape](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a4fa138c532b3c22ce0ae157b33b6c6ec8a7c8a2a9116bf51500fe416508e6b4.mp4)

The keyboard belongs to the player: space plays and pauses, the arrows move 5 seconds, comma and period move one frame, brackets change the speed, and F fills the window. Frame step and speed have no buttons.

## Recordings on another machine

The app does not read the file itself. It asks the home's daemon to open the file, and gets a ticket: an address that serves the file in pieces. Playback starts before the whole file has arrived.

```mermaid
sequenceDiagram
  participant P as Player in the app
  participant H as Home's daemon
  participant O as Outpost with the file
  P->>H: open this recording
  H-->>P: ticket
  P->>H: bytes for 7:30
  H->>O: the same bytes
  O-->>P: picture
  Note over P,H: the daemon restarts, or the profile changes
  P->>H: open it again
  H-->>P: new ticket
  P->>H: bytes from the same time on
```

A ticket ends with the app's connection and with the profile. The player then asks for a new one and stays at its time, playing or paused. When the outpost itself is gone, the recording plays from the copy the home keeps. With no copy, the player says which machine is unreachable and loads by itself once that machine is back.

## Boundaries

- A paused or hidden player sets no timer and repaints nothing: 0.01 s of CPU in 60 s, paused in the ask's panel.
- A video tile is part of its desktop. It keeps its time in a window of its own, on another desktop, and while another profile shows. After the app restarts it is back at its start, paused.
- When the profile changes, attn closes an ask's side panel, as before. The link then plays on from where the recording was.
