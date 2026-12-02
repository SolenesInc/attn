attn's native app now builds on Rune's fork rebuilt on upstream's `dev`. The fork's `main` took the rebuild in one merge (`b88020484`), so later syncs merge upstream instead of picking commits one at a time. `scripts/rune-bump` no longer picks; it runs the tests that `FORK.md` names, in their own crates and test targets.

What users see change:
- Upstream behaviour comes along: the focused field's caret blinks, steady after 60 s idle. The macOS Window menu is the system's full one.
- On Linux, one wheel notch scrolls 120 pt, as Chromium does there. macOS is unchanged.

Fixed on the way:
- Nerd Font icons (fold carets, the "To <session> ▾" caret) drew as boxes.
- A header click missed its tile when a daemon update grew the tile before it in the same frame.

Idle CPU is unchanged on the Mac, resting memory is about 14 MiB lower, and a cold `rune` test build peaks at 12.3 GB.

![Window menu, new and old](https://land-feed.caketroll.cloud/m/SolenesInc/attn/9bcc48dd7d8cc648380cb0aba7ce3bc14942d25dde51d8ba7c8fb6b0bf9044fc.png)
