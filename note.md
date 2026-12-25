# The video player's engine stands apart from its drawing

Nothing a person sees changes. Playback and the drawing of the built-in player shared one struct, so nothing else could play a video. A module's screen is to show a video next (`ui.video`, seed s-aw6xge), and it needs the playback without the player's own controls.

```mermaid
flowchart LR
  subgraph before[Before]
    A[files/player.rs<br/>Video: playback, pointer, full screen, position line]
  end
  subgraph after[After]
    P[files/player.rs<br/>Face: pointer, full screen, position line, what was last drawn] --> V[files/videos.rs<br/>Video: player, position, speed, seeking, reload]
    M[a module's ui.video, next] -.-> V
  end
```

- `videos.rs` keeps one `Video` for each place, asks the home for its file, plays or pauses it, and says when to look at it again.
- `player.rs` keeps one `Face` for each place: what the drawing alone needs. It tells the engine which videos show and how wide their position lines are, because that width sets how often the line has to move.

The player's own tests did not change.
