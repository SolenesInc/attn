---
name: a-catchup
description: Catch up on what changed since your last message, check for stale work, and send waiting calls in an ask.
disable-model-invocation: true
---

# Catch up

Catch the user up on what changed in this conversation since their last message before this command, check whether the work is still needed, and put every waiting decision where the user can decide it cold.

Count direct user input, quick captures, ask answers, and peer messages sent with `--as-user` as messages from the user (not attn rings, peer messages from agents, seed updates, PR watch updates, supervisor notices, automations, or subagent results). Assume the user remembers their last message and nothing after it; after a long pause, add one sentence on what this work is and why it matters.

Write in plain spoken words focused on user impact ("the tests pass", not "CI is green"). Omit commit hashes, file paths, commands, build numbers, and test counts unless the user needs one to act. Name PRs, branches, seeds, and sessions the way the user knows them, adding the short id or seed id when a call acts on it.

## Gather what changed

Keep gathering read-only: change no code, branch, working tree, seed, app, job, or external service. The only allowed outputs of this turn are your reply, one ask (for waiting calls or to show a published artifact), a markdown file opened with `attn open` when showing visuals without a new ask, or an artifact published for a recording, chart, or interactive visual.

If compaction hid the user's last message or later work, read this session's transcript with `attn session transcript`.

Collect your work, subagent/delegate reports, and messages since that message. Inside attn, call the matching attn tools (in `attn_record`/`attn_do`, `ask`, and `skill`) when available, or run the `attn` CLI commands below:

- `attn presence` for this session and the seeds it tends.
- `attn session list --tree` and `attn session list --closed` separately to find live, waiting, and closed delegates; inspect live delegates passively with `attn agent peek` (see `converse-and-observe`) and dormant/closed ones with `attn session show` and `attn session transcript`.
- `attn seed show` and `attn seed ls` (by plot) for checks, waits, seeds armed to harvest on merge, and seed files holding screenshots, GIFs, or recordings.
- `attn pr ls` plus live GitHub checks for PRs and CI runs this session touched.
- `attn ask list` and `attn ask show` for asks already open on this session, its seeds, or its delegates.
- `attn artifact list` to reuse existing artifacts instead of republishing them.

Outside attn, gather from Git, live GitHub, and this conversation.

## Check for stale work

When working in a Git repository or tracking a PR, fetch `origin` without changing any local branch or working tree, then check the default branch and live GitHub:

- Was this PR already merged or closed?
- Does the problem still exist on the default branch, or did newer code fix or supersede it?
- Is another PR, seed, or teammate further along?
- Did default-branch changes introduce conceptual conflicts (changed APIs, invariants, or moved/deleted paths) that a clean rebase would hide?

Propose **Drop** only when the evidence is clear, never on a borderline call. When dropping is clear, make it the first waiting call and list the exact PRs, seeds, and cleanup steps you will run after approval. When work still matters but drifted or hit conceptual conflicts, include rebasing and modernizing (or the smallest credible rewrite) as a waiting call.

## Sort the waiting calls

A waiting call is a decision or step only the user can take (product choice, approval, irreversible action, dropping stale work, rebasing and pushing, or access you lack). Include calls still waiting from before their last message. Exclude work you can do yourself and steps the user did not ask for unless already pending, irreversible, and waiting on the user (give those one line and no visual). Never invent a call.

One call can group several items (such as PRs ready to merge). For each item, gather its link or id, user impact, evidence behind your pick, risk, and your pick. Write "unknown" for a missing fact the call needs.

## Visuals

A visual is a screenshot, GIF, recording, Mermaid diagram, HTML chart artifact, or generated image — not a Markdown table.

Include a visual only when it explains a change faster than prose (architecture/flow, PR stack or seed dependency chain, before/after of a fix, or options side by side). Never draw a status list, a list of waiting calls, or disconnected boxes, and never repeat the same fact in both text and visual. Keep diagrams compact enough to scan at a glance, using plain labels. For a code diff walkthrough, offer `review` instead of rebuilding a diff here.

Because terminal and chat conversations do not render inline images, videos, or Mermaid diagrams, route visuals to a surface that renders them:

- **Existing screenshots and GIFs:** embed unchanged with `![alt](path)` in the ask, or in a markdown file outside the tracked tree opened with `attn open` when inside attn with no new ask (local paths outside attn). If a visible change lacks a screenshot, note "No screenshot yet" on its summary line and describe what changed.
- **Flows, stacks, dependencies, before/after:** compact `mermaid` block in the ask or markdown tile (small text diagram in terminal/outside attn only if it fits cleanly; see `showing`).
- **Recordings, real-data charts, interactive options:** read `artifacts` (`attn skill --reference artifacts`), publish an HTML artifact with `attn artifact publish`, and link `attn://artifact/<id>` in the ask and reply. Fall back to the local file path if `artifacts_enabled` is off, outside attn, or over the size limit.

## Deliver the catchup

Keep the summary brief and spend detail on the waiting calls. Never drop items or collapse a list into a count. Links add depth, but the text alone must suffice to decide.

Open with one short sentence naming what waits on the user (or that nothing waits). If nothing happened and nothing waits, say so and stop.

Summarize what happened as one short bullet per thing the user asked for: what came of it, whether it is done, running, failed, or unchecked, and any bug fixed along the way. Never mark an item done while it still waits on the user, and omit details that belong in the waiting calls. Follow with up to three short lines that change what the user knows or must do, then one line naming any remaining work you can do yourself.

### When new calls wait on the user

When asks are available for this session, read Asks (`attn skill --reference ask`) and open one ask with everything needed to decide cold:

1. Visuals first (screenshots/GIFs, Mermaid, `attn://artifact/<id>` links).
2. The short summary (plus one-sentence orientation if cold), one line for remaining self-service work, and existing open asks from `attn ask list` by subject and id so nothing is duplicated.
3. Structured question blocks (`:::question` or `:::question-multi`) for each new waiting call, with `Recommended:` set to your pick and any prerequisite or irreversible consequence stated.

Shape each question to the call:

- **One item:** the call, your pick, link/id, user impact, evidence, and risk (even if low). Mention cost of waiting only if more than delay (deadline, data loss).
- **Many items sharing a call:** state the call and shared pick once, then list items riskiest first with link/id, impact, evidence, and risk; note per-item picks only where they differ.
- **Options:** list every weighed option with gain and cost (plus current state if any); pair screenshots with options when available.

Keep the conversation reply to a short pointer: the opening sentence, any `attn://artifact/<id>` addresses, remaining self-service work, and the new (and existing) ask subjects/ids. Do not repeat the ask body in the reply.

When asks are unavailable or outside attn, put the summary and calls directly in the reply using the same shapes, and inside attn open visuals in a markdown tile via `attn open`.

### When no new calls wait on the user

Put the opening sentence, summary, and pointers to any existing open asks in the reply.

If you published an artifact, follow `artifacts` (`attn skill --reference artifacts`) so it opens on every surface: open an informational ask (no question blocks) linking the artifact when asks are available, or a markdown tile via `attn open` when asks are off inside attn. Do the same with `attn open` for screenshots, GIFs, or Mermaid diagrams inside attn without an ask (local paths outside attn).

## After the user confirms

Act on cleanup or branch updates only after user approval:

- **Drop confirmed:** close only this session's own PRs and obsolete GitHub issues with a one-line reason; never close or merge a teammate's PR (leave shared issues open and post a handoff note only if approved). Inside attn, unwatch dropped PRs (`attn pr unwatch`), wither obsolete seeds, and follow Wrap up (`attn skill --reference wrap-up`).
- **Rebase and modernize confirmed:** inspect base-branch changes for conceptual conflicts first; if the implementation no longer fits, stop before pushing and propose the smallest credible rewrite. Otherwise rebase onto the fetched base (using a disposable worktree if the checkout has uncommitted edits), verify with `git range-diff`, run focused checks, and push with `--force-with-lease` only when authorized.

Adapted from
[ketchup](https://github.com/cursor/plugins/blob/main/pstack/skills/ketchup/SKILL.md)
in Lauren Tan's pstack and
[catch-up](https://github.com/t3dotgg/tstack/blob/main/skills/catch-up/SKILL.md)
in Theo Browne's tstack, both under the MIT license, adapted for attn's sessions, garden, asks, and artifacts.
