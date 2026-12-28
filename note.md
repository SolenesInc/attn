# A closed agent's tile no longer stays frozen over Home

In attention queue flow, settling one turn slides its tile away and brings in the next. If you settled that next turn right away, or pressed a sidebar key while the first tile was still moving, the first tile could stop halfway and stay there: drawn over the sidebar and Home, with no way to close it except opening another desktop.

Take agents A and B, both waiting for you. You settle A, its tile starts to slide left, and 80 ms later you settle B. Nothing is left to do, so attn shows Home:

```mermaid
stateDiagram-v2
    [*] --> Sliding: you settle A, its tile slides away
    Sliding --> Gone: the slide ends
    Sliding --> Parked: you settle B at once and Home replaces the desktop
    Parked --> Frozen: before, nothing moved A's tile again
    Parked --> Gone: now, A's tile leaves with the desktop
```

The fault was in Rune, the library that draws attn's window. Rune keeps a part of the window that leaves the screen ready for its return, and stops everything that moves in it. It overlooked a tile that was still on its way out, so that tile stayed drawn.

attn now builds from the same Rune commit as before plus this one fix, on a patch branch in attn's own copy of Rune. The weekly Rune update carries the fix along until Rune itself has it.

On a running app, the check that used to catch the frozen tile now passed 20 times out of 20, and so did every other Queue flow check. The "Known fault" line is gone from that feature's card.
