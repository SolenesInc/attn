---
name: a-catchup-video
description: Catch up with a short subtitled video of slides for what changed, and send waiting calls in an ask.
disable-model-invocation: true
---

# Catch up video

Follow [Catch up](../a-catchup/SKILL.md), but show what changed in a short subtitled video instead of its summary and static visuals. Start the window at the last message the user wrote before this command, not before any earlier catchup. Beyond Catch up's allowed outputs, this turn may only write the video and its HTML wrapper outside the repository's tracked tree and open the `.mp4` locally when falling back from an artifact.

When the video shows a call's options, give each option in the ask or reply the exact name the video gives it. If rendering fails, say so in one line and still deliver the waiting calls as Catch up describes.

## Slides

Start from the screenshots, recordings, diffs, seed files, and data the work produced, not the conversation's prose about them. Before you draw, write the one sentence the user should leave with and one line per slide. Drop every slide that does not change what the user knows. Use at most 10 slides, and prefer fewer. Keep both planning notes out of the ask and reply.

Give each slide one point. Build the slides on one picture and evolve that picture from slide to slide instead of cutting to an unrelated image. Use each color and shape to mean the same thing on every slide. Show the work in pictures, such as how a system works, a pull request stack or seed dependency chain with each item's state, a before and after of a fix, or options side by side. Point at what changed with arrows, highlights, and motion. Never make a slide a bullet list, a status list, a table, or disconnected boxes.

Keep text to the minimum. Place each label directly on the thing it names, in plain spoken words instead of tags like "Tests: pass". Never caption what a picture already shows, and never repeat a fact across slides or in the ask and reply below.

Show what came of each thing the user asked for, and whether it is done, still running, failed, or not checked. When the staleness check found obsolete work or branch drift, show that clearly. Never show something as done while it still waits on the user. Show any bug found and fixed along the way. If a visible change has no screenshot, say "No screenshot yet" on its slide and name what changed on screen. Draw only from verified facts. Never invent a number, and never draw or generate a picture of a screen you did not capture.

## Subtitles

Give each slide one short subtitle line, about ten words, that states the slide's point the way you would tell the user, based only on what that slide shows. Say what the picture means instead of reading out its labels. Place the subtitle in a fixed-height strip below the slide that stays empty except for the subtitle, so it never covers the slide. Size the text so it stays readable at tile width and on a phone screen.

## Render and verify

Render one silent landscape `.mp4` video with motion between slides, outside the repository's tracked tree (such as a temporary folder or the seed folder). Make every frame the slide itself, edge to edge, above its subtitle strip. Render frames directly from the slides instead of recording a screen, and burn each subtitle into its slide's frames for the slide's whole hold.

The hold is the time a slide stays fully on screen, excluding the motion into or out of it. Hold each slide long enough to read the words it adds, at least one second for every three words. A slide adds its subtitle and every word that was not on the slide before it, including any label it changes. The first slide adds all of its words. Words inside a screenshot do not count.

Before you publish or share the video, inspect the rendered file:

1. Check one frame from each slide at tile and phone size to confirm that the subtitle is readable and covers nothing.
2. Measure each slide's hold by matching the video's frames directly to the slide image, not with a still-frame detector, which counts the faint ends of a fade as still.
3. Compare each slide's added word count against its measured hold. Fix any slide that cannot be read in that time, render again, and check again.

## Deliver the video and calls

Terminal conversations and chat tiles do not play `.mp4` files inline. Deliver the video through an attn artifact when possible:

1. Check `attn settings get artifacts_enabled` and read Artifacts (`attn skill --reference artifacts`). Publishing inlines relative media as base64, which expands the `.mp4` by about a third, so compress the `.mp4` to leave headroom under the snapshot limit in Artifacts (and under its phone warning size when visual clarity allows).
2. When `artifacts_enabled` is on and the inlined snapshot will fit under that limit, write a minimal self-contained HTML page beside the video with a responsive `<video controls autoplay muted playsinline loop>` player and publish it with `attn artifact publish <file.html> --name catchup-video`.
3. When `artifacts_enabled` is off, you run outside attn, or `attn artifact publish` refuses the snapshot for size, keep the `.mp4` outside the tracked tree, give its file path in the reply (and in any ask), and open it locally (`open` on macOS, `xdg-open` on Linux) only when you share the user's machine and display.

Then deliver the video link and calls as Catch up describes:

- **When new calls wait on the user and your launch guidance has a section on asking the user:** open one `attn ask` that links the video artifact (such as `[Watch catchup video](attn://artifact/<id>)`) or gives the local video path when no artifact was published, names any already-open asks from `attn ask list`, lists any remaining work you can do yourself in one line, and presents each new waiting call as structured question blocks. In the conversation reply, write Catch up's opening sentence, the `attn://artifact/<id>` address (or local video path), one line naming any remaining work you can do yourself, and a short pointer to the ask.
- **When no new calls wait on the user and you published an artifact:** a bare `attn://artifact/<id>` link in a conversation reply cannot be opened in a chat tile or on the phone. When your launch guidance has a section on asking the user, open an informational `attn ask` (with no question blocks) linking `[Watch catchup video](attn://artifact/<id>)` so the video opens in the app and on the phone. When asks are off inside attn, write a short markdown file outside the tracked tree linking `[Watch catchup video](attn://artifact/<id>)` and open it with `attn open <file.md>`. In the conversation reply, write Catch up's opening sentence, the `attn://artifact/<id>` address, one line naming any remaining work you can do yourself, and a pointer to the ask or any already-open asks from `attn ask list`.
- **When asks are off, you run outside attn, or no artifact was published and no new calls wait:** write Catch up's opening sentence, the `attn://artifact/<id>` address (or local video path, with `attn open <file.md>` linking any published artifact inside attn), one line naming any remaining work you can do yourself, and any waiting calls or pointers to already-open asks under it.

Adapted from
[ketchup-video](https://github.com/cursor/plugins/blob/main/pstack/skills/ketchup-video/SKILL.md)
in Lauren Tan's pstack, under the MIT license, delivered through attn's artifacts and asks.
