Typing `/` in a chat now opens the command autocomplete popup floating above the composer instead of pushing the dock and conversation around. The composer card, live calls card, queued messages, and conversation history stay completely still while the popup opens, filters, completes, or closes. Only the popup itself animates, scaling smoothly in and out from the edge above the composer without bounce.

Before this change, the slash menu was laid out inside the chat dock right above the composer card. Opening or filtering it changed the dock's height, squeezed the conversation viewport, and displaced the composer in shorter tiles. Because the tile column applies a bouncy spring to tile layout changes, every keystroke that opened, resized, or dismissed the menu bounced the composer too.

Now the slash popup mounts in the window's overlay layer for both the main window and popped-out chat windows, anchored above the composer card at the same width and shrinking to scroll in short windows instead of flipping below the composer. Filtering updates rows immediately inside the overlay so the list does not lag or fade stale entries, clicking a command keeps focus in the composer without clicking through to what sits behind the popup, and clicking outside or leaving the composer dismisses it.

```mermaid
flowchart LR
  subgraph Before
    B1[Tile column with bouncy row spring] --> B2[Chat dock]
    B2 --> B3[Slash menu in flow]
    B2 --> B4[Composer card]
  end
  subgraph After
    A1[Window overlay layer] --> A2[Floating slash popup]
    A2 -. anchored above .-> A4[Composer card]
    A3[Chat dock] --> A4
  end
```

Before: the slash menu took space inside the chat dock, pushing the working calls card and conversation upward.

![Before: inline slash menu displacing dock and conversation](https://land-feed.caketroll.cloud/m/SolenesInc/attn/9bb9ac3f7b7ac30929f2e23c96fcf44f442775501b768b2f4b53132758583976.png)

After (dark): the slash menu floats directly above the composer card at matching width, leaving the composer and conversation untouched.

![After dark: floating slash popup above composer card](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a971a80a21770f0f3db1a5ad6443108afbfd82906df086dc03b14aec93f00535.png)

After (light): the same floating popup in the light theme.

![After light: floating slash popup in light theme](https://land-feed.caketroll.cloud/m/SolenesInc/attn/dca13520903c7cf56fd1b6a81bdd79c1ffd8c9e9aacf56b27b23fb00e3968776.png)
