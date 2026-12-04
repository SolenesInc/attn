A markdown reading's widths now have one owner, `attn_ui::system::laid_out`: every surface hands it its prose measure and measured column, and clippy refuses `MarkdownStyle::text_width`, `prose_measure`, `prose_width` and `diagram_max_width` anywhere else. The new `tests/wire/wide_blocks.rs` holds the document tile, the seed tile and the asks panel's document to one rule (prose at the measure and centred, tables and pictures to the column's edges, at the top level, in a list and in a quote); the next slices of the wide-blocks plot add diagrams, the asks sheet and the seed pages to it.

Ask pictures now decode for the column they draw in rather than for 640 pt, so a picture in an ask is sharp on a wide window (before, then after, on a 2560×1440 window at 2×):

![Ask picture, before and after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f56f41a38800c5610ff2752fad75ab3854c81c3fa8625ad952e2819c1dd2fa85.png)

The screenshot tour shows no other pixel change (375 screens, base `8c0c3842e`).
