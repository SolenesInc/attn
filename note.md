Wide Markdown table headers in chats no longer vanish after you scroll past them and wait or trigger a glyph atlas update.

Overflowing wide tables in chat messages use a tinted header row with a right-edge horizontal fade, so Rune isolates the header row into its own offscreen layer. When you scrolled the chat vertically, Rune reused that layer's texture at its new vertical position and updated its screen quad, but skipped rewriting the layer's offscreen projection uniform. Later, when an idle trim or a glyph atlas update forced that kept layer to re-encode on a stationary frame, Rune re-uploaded the old projection (or skipped the upload while descriptors were still confirmed), drawing the header at its new coordinates through the old position's viewport. Once the scroll distance exceeded the header's height, the header painted outside its target and turned blank until idle rest dropped the target two seconds later.

The pinned Rune patch branch (`patch-kept-layer-projection-05f5d0096`, carrying both `patch-exit-under-parked-memo` and this fix on top of `05f5d0096`) updates the kept-layer re-render path (`sync_kept_layer_reuse`) to refresh the slab projection to the layer's current rectangle (`write_projection_cached`) before re-encoding. When the projection already matches and is confirmed, no extra upload happens; when it moved via relative-translation reuse or donor salvage, the GPU receives the current rectangle before drawing.

```mermaid
flowchart LR
  S["Scroll table by dy >= th height"] --> R["Reuse offscreen texture, quad moves to y1, slab projection stays at y0"]
  R --> T["Later trim_unused or glyph atlas bump on kept plan"]
  T --> F["sync_kept_layer_reuse writes projection for y1 via write_projection_cached"]
  F --> D["Re-encode header into y1 target, header stays visible"]
```

Wide chat Markdown table after scrolling 110 pt vertically and forcing a kept-layer re-render via `trim_unused` — the tinted header row (`Column Alpha` through `Column Golf`) and its right-edge fade remain intact:

![Wide chat Markdown table header intact after scroll and trim_unused](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f5450e451cf02611f4411b0300369d0f1938429995af3b6a2f601745c48b199f.png)
