Long links wrapped across many terminal rows now underline in full and open intact from any row, even when the top of the link scrolled into history or its tail extends below the viewport while scrolled back. Drag-selecting, triple-clicking, or copying command block output now joins soft-wrapped rows back into unbroken lines without injecting line breaks or losing spaces at wrap boundaries, while preserving hard line breaks. Plain selection copy strips shared leading indentation after joining wrapped rows (so continuation rows no longer prevent dedenting), whereas command-block output copy preserves each line's leading indentation.

Previously, terminal link scanning stopped after 6 wrapped rows and stopped at the viewport's top and bottom edges. A 675-character OAuth sign-in URL in a 74-column terminal wraps across 10 rows, so hovering rows 1–6 truncated the URL mid-query and hovering rows 7–10 found no link at all (letting an ID substring inside the URL claim the click instead). Plain drag-copy and command-block copy also joined every visual row with a newline, breaking pasted URLs, and triple-clicking selected only a single visual row. On rows where a wide character wrapped to the next line, Ghostty's structural padding cell (`GHOSTTY_CELL_WIDE_SPACER_HEAD`) also read back as a space.

Hovering the ninth row of a 720-byte URL in a 73-column shell underlines every wrapped row, triple-clicking selects and copies the full logical line, and drag-selecting across the wrapped rows copies the exact unbroken URL with zero line breaks:

![Wrapped sign-in URL](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a9fb908dd909284175e872b8280524134c602c6938ebf30ddeb7e673864ed27b.gif)

Before and after link scanning and wrapped copy:

```mermaid
flowchart LR
  subgraph Before
    B1["Pointer cell"] --> B2["Scan 6 rows inside viewport"]
    B2 --> B3["Truncated URL / missed in scrollback"]
    B4["Selection or block rows"] --> B5["Join every visual row with newline"]
  end
  subgraph After
    A1["Pointer cell"] --> A2["Scan up to 64 absolute screen rows"]
    A2 --> A3["Full URL; overlays clipped to viewport"]
    A4["VT reads omit SPACER_HEAD & SPACER_TAIL"] --> A5["Join rows where row_continues is true"]
    A5 --> A6["Unbroken URL copy and full-line triple-click"]
  end
```

When a 10-row OAuth URL has its first 5 rows above the top of the viewport, scanning absolute screen rows (`0..history + rows`, capped at 64 rows as a tripwire past healthy URLs) recovers the full URL from row 0 of the viewport while keeping underline overlays clipped to visible rows. Joining soft-wrapped rows in `join_wrapped_lines` before cleanup preserves typed spaces that land on the right edge of a wrapped row, while omitting `GHOSTTY_CELL_WIDE_SPACER_HEAD` at the VT boundary prevents wide-character wraps from injecting phantom spaces (preserving cell column indices for link detection). Command-output filtering keeps reading physical screen rows so clicking a hit on a wrapped continuation row or after wrapped output always scrolls that row into view.

Trade-off: hover scanning now reads up to 64 screen rows across scrollback whenever the pointer enters a new cell or when output, scroll, or resize marks hover state stale; stationary pointers over an idle terminal do no work.
