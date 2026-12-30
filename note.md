Narrowing a terminal mid-update during `attnd update start` no longer leaves stale lines above the redrawn fleet block, and failed or skipped rows in `attnd update start` once again show their next-step action (such as `; Update outpost`) in both live TTY and append-only output.

Previously, the live renderer stored the previous frame's visual row count at the width of the prior draw. When the window narrowed from 80 to 30 columns before the next redraw, the reflowed previous frame occupied more rows than the stored count, so cursor-up stopped short and left stale lines above the new frame. Storing the previous frame's lines (`last_lines`) and counting `visual_rows_for_frame(prev_lines, self.term_width)` at redraw time uses the terminal's current width.

`format_row_state` also gated `; <action>` behind `include_metadata`, which dropped actions like `Update outpost` from failed and skipped rows during `attnd update start`. Failed and skipped rows now always include `; <action>` across both `attnd update start` and `attnd update status`.

Example settled failure output on a TTY:

```text
Updating fleet to 0.20.0
  ai-sandbox         staged
  lynx               failed (refused): build signature mismatch; Update outpost
  oma                staged
Update failed: could not stage lynx: build signature mismatch. attn did not restart
To update without it: make install WITHOUT=lynx
Log: /tmp/attn-pty-update.log
```
