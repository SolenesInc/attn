---
name: a-catchup-video
description: Catch up with a short subtitled video of slides for what changed, and send waiting calls in an ask.
disable-model-invocation: true
---

# Catch up video

Follow [Catch up](../a-catchup/SKILL.md), replacing its text summary and static visuals with a short subtitled `.mp4` slide video. Start the window at the user's last message before this command (not before an earlier catchup). Beyond Catch up's allowed outputs, you may also write the video and its HTML wrapper outside the tracked tree and open the `.mp4` locally when falling back from an artifact.

Match option names in the ask or reply exactly to the names shown in the video. If rendering fails, say so in one line and still deliver the waiting calls as Catch up describes.

## Slides

Start from real artifacts (screenshots, recordings, diffs, seed files, data), not conversation prose. Plan the takeaway sentence and one line per slide first, dropping any slide that adds nothing new (keep those notes out of the ask/reply; use at most 10 slides, fewer when possible).

Give each slide one point, evolving one visual with consistent colors and shapes instead of cutting between unrelated images. Point at changes with arrows, highlights, and motion. Avoid bullet lists, status lists, tables, and disconnected boxes. Place minimal plain-spoken labels directly on elements rather than repeating them in captions, across slides, or in the ask below.

Cover each item the user asked for (done, running, failed, unchecked — never "done" while waiting on the user), any staleness or drift found, and bugs fixed along the way. For a visible change without a screenshot, write "No screenshot yet" on its slide and describe what changed.

## Subtitles

Give each slide one short subtitle (~10 words) stating what the slide means rather than reading out labels. Place it in a dedicated fixed-height strip below the slide so it covers nothing, sized to stay readable at tile and phone widths.

## Render and verify

Render one silent landscape `.mp4` with transitions between slides outside the tracked tree (temp folder or seed folder). Render frames directly from the slides rather than screen-recording, burning each subtitle into its slide's full hold.

Hold each slide (excluding transitions) at least 1 second per 3 added words — counting the subtitle plus any new or changed label (all words on slide 1; excluding text inside screenshots).

Before sharing:

1. Inspect one frame per slide at tile and phone widths to confirm subtitles are readable and cover nothing.
2. Measure each slide's hold by matching frames directly against the slide image (not a still-frame detector, which miscounts fades as still).
3. Verify each slide's added word count fits its measured hold; fix and re-render any slide that is too fast.

## Deliver the video

Because terminal and chat tiles do not play `.mp4` inline:

1. Check `artifacts_enabled` and read Artifacts (`attn skill --reference artifacts`). Base64 inlining expands `.mp4` by ~33%, so compress the `.mp4` to fit under the snapshot size limit (and phone warning size when clarity allows).
2. When `artifacts_enabled` is on and it fits, write a minimal self-contained HTML page beside the `.mp4` with a responsive `<video controls autoplay muted playsinline loop>` player and publish it with `attn artifact publish <file.html> --name catchup-video` (or `artifact_publish({path, name: "catchup-video"})`).
3. Otherwise keep the `.mp4` outside the tracked tree, share its path in the reply/ask, and open it locally (`open` on macOS, `xdg-open` on Linux) only when you share the user's machine and display.

Deliver the resulting `[Watch catchup video](attn://artifact/<id>)` link (or local path) and waiting calls using Catch up's delivery rules (`ask`, informational `ask`, or `attn open`).

Adapted from
[ketchup-video](https://github.com/cursor/plugins/blob/main/pstack/skills/ketchup-video/SKILL.md)
in Lauren Tan's pstack, under the MIT license, delivered through attn's artifacts and asks.
