# A module's screen can draw a slider

A module can now draw a slider: a line with a thumb that you drag, or move with the arrow keys, Home and End. Before this, a module that wanted a volume or a zoom had to build one from buttons.

The slider's states. The thinner line below it is the video player's while it plays, which a module cannot ask for yet.

![The slider in its states](https://land-feed.caketroll.cloud/m/SolenesInc/attn/40875df37524d36090d92690fd9915ceefb6348f604a94eca6e6cf8f883b48f0.png)

A module's author writes:

```lua
ui.slider({ key = "volume", label = "Volume", value = volume, onChange = function(event)
	volume = event.value
end })
```

attn moves the thumb, not the module's script. While you drag, the line follows the pointer at the next paint and the script does not run at all. The script hears the new value once, as you let go or press a key. Escape puts the thumb back and tells the script nothing.

```mermaid
sequenceDiagram
    participant You
    participant attn
    participant Script as Module's script
    You->>attn: drag the thumb
    attn-->>You: the thumb follows, frame by frame
    You->>attn: let go
    attn->>Script: onChange({ value = 0.8 })
    Script-->>attn: draws again with value = 0.8
```

A drag goes on when the screen draws again meanwhile, or when a new version of the module loads. attn's own video player uses the same slider for its position line, and looks and works as before.

Module screens are still behind the experimental setting `modules_enabled`, off by default. This is the second of three steps towards a video player that is itself a module. The next one lets a module show a video, and lets this slider follow it.
