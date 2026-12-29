Inline sign-in and sign-out terminals in Settings and the model picker now look and behave like proper terminals instead of cramped, unframed boxes, and dragging backwards across terminal text copies both endpoint characters reliably.

Before this change, starting a chat sign-in in Settings opened a borderless 11-row rectangle with the full executable path in its header, text pressed against the edges, and an initial PTY spawn size hardcoded to 80×24 before the first resize. On short windows (`800×600` at `1.5×` text scale), the model picker's fixed 302 pt columns pushed its footer hints into the dock and composer chip below, and the narrow Settings row wrapped `Cancel` onto a separate line below the status. Dragging a selection backwards across wrapped lines also dropped both the first and last cells because the drag endpoint offset always added 1 to the moving cursor rather than the upper endpoint.

## Framed sign-in terminal and Settings layout

Sign-in terminals now render inside a rounded 1 pt card (`SetupTerminal`) whose border highlights when the terminal holds keyboard focus. Contrasting header and footer bars separate the shortened command (`codex login` rather than the full shim path, while still sending the full path and environment in the spawned command) and the platform link-click hint (`⌘-click links` on macOS, `Ctrl-click links` elsewhere) from a padded terminal viewport drawn on the active terminal color scheme's background.

In Settings → Chat, the sign-in area now stands 440 pt tall (~17 visible rows) across the full card width. Only rows with an active sign-in or sign-out shell keep their single `Cancel` button beside the agent title on narrow screens; ordinary Settings rows and other sections keep their standard wrapping behavior.

Before, Settings → Chat showed an unframed 11-row box with the full executable path and no viewport padding:

![Settings sign-in before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/64bc1bedbb8f5f5d0eedc0bd282ae3c5d8cc752441b098e1ce479f8be0d3e583.png)

After, the same sign-in shows a 17-row framed terminal with a focused border, shortened command header, padded viewport, and link-click footer in dark and light appearance:

![Settings sign-in dark focused](https://land-feed.caketroll.cloud/m/SolenesInc/attn/1524470b085da22efaed744e28cee1e052765ddb1a6775bf336fcfd4f33d96d4.png)

![Settings sign-in light focused](https://land-feed.caketroll.cloud/m/SolenesInc/attn/9ea1951a4ca4c284ca4545c70f89c627742c84110e169e7716ba7788ebee1ab7.png)

Moving focus away from the terminal relaxes the outer border to the resting stroke while leaving the surrounding Settings groups untouched:

![Settings sign-in dark unfocused](https://land-feed.caketroll.cloud/m/SolenesInc/attn/615a4a916ae69fccb7c73dc84d8ad7d8d9499a0ae7a7537292979ba129c6c595.png)

At `800×600` with `1.5×` text scale, `Cancel` stays right-aligned beside `Codex` and `Signing in` above the terminal, and scrolling the Settings body reaches the bottom prompt and link-click hint:

![Settings sign-in narrow top](https://land-feed.caketroll.cloud/m/SolenesInc/attn/933054765dbd84a7867431b0bfcb16cedae6091f7e024678806198d115ac0cec.png)

![Settings sign-in narrow bottom](https://land-feed.caketroll.cloud/m/SolenesInc/attn/cc5841ae1a78eec07932c5b1502f92c2ec405e921ae78e67a88ba358ee4538ad.png)

## Model picker fit on short windows

Allowing the model picker's column container to shrink below its 302 pt preferred height keeps the framed terminal and the picker's keyboard hints inside the popover on short windows while preserving the full 302 pt height when room allows.

Before, on `800×600` at `1.5×` text scale, the picker overflowed the window and its footer hints collided with the dock and composer chip:

![Narrow model picker before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d927f45e80bc0872459fbc641d412703cde8efcf6ed7ea3e9c195d346d5304a1.png)

After, the narrow picker fits inside the window with zero overlaps in dark and light appearance, and the standard `1440×900` picker keeps its full column height:

![Narrow model picker dark](https://land-feed.caketroll.cloud/m/SolenesInc/attn/3a9b860fe8363a64b5e942ecd5fb7f9cf6abfe6068f13501d7569ba3da03ac8f.png)

![Narrow model picker light](https://land-feed.caketroll.cloud/m/SolenesInc/attn/5f6554391cc49d7b6fa24621d6123c92ecd0e02ad3cc3d58036be225e19175ab.png)

![Standard model picker dark](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a4bf6d7220591c4e285673267cdeb4a00ce4689dc9b1707200dd9edc6c97e114.png)

The `Blocks/Setup` gallery sheet shows the terminal frame across unfocused, focused, narrow, and smallest widths in both appearances:

![Blocks Setup gallery dark](https://land-feed.caketroll.cloud/m/SolenesInc/attn/40ddf3d6534271b41e2c5bc2df43ed19243da7ec08e0e99ee3cec3ce0bf47a6c.png)

![Blocks Setup gallery light](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6e3abeef01960efcea9f36fcbe9dd02ce25f5cad173d55717c6ac697283c21de.png)

## Layout-sized shell spawns and retry safety

Sign-in and sign-out shells now wait for the terminal viewport's first layout pass before sending `spawn_session`, so the PTY starts directly at the visible grid size (`82×17` in standard Settings, `23×17` in narrow Settings) instead of spawning at `80×24` where early output before the first resize could wrap at the wrong column width or clip in the non-reflowing VT.

Delayed replies and rapid retries stay clean in both orderings:

- If the picker closes before a slow provider replies, nothing spawns while the shell is hidden. Reopening the picker (before or after the reply arrives) spawns once at the laid-out size; closing the last chat cancels the flow immediately without spawning or unregistering, even if the chat closed before `Waiting` arrived (`end_unasked` runs on the `Waiting` transition before queuing a shell).
- Retrying sign-in while a cancelled outpost shell is still unregistering keeps the new pending spawn alive by reusing the held-binding check (which excludes locally closed sessions) when pruning `Spawn::Unsized`.
- Late cancellation acknowledgements for flows already ended locally on `Cancel` are ignored in `accounts::answer`, and initial `chat_sign_in` callbacks check that their `request_id` still matches the active `Signing::Starting` attempt, so stale replies or cancel receipts from an earlier attempt never spawn over or close a replacement sign-in terminal.

```mermaid
sequenceDiagram
    participant User
    participant App as Native app (accounts + held_shell)
    participant Layout as Viewport layout pass
    participant Daemon

    User->>App: Connect / Sign out
    App->>Daemon: chat_sign_in / chat_sign_out
    Daemon-->>App: Waiting (command, env)
    App->>App: Queue Spawn::Unsized (skip spawn if hidden)
    Layout->>App: on_layout_tx(width, height)
    App->>Daemon: spawn_session(cols, rows from layout, full typed cmd)
    Daemon-->>App: SessionRegistered + TerminalBindingsUpdated
    App->>User: Render framed SetupTerminal at exact grid size
```

## Backward drag selection endpoints

Terminal drag selection now stores the pressed anchor column alongside the mark-tracked anchor row and always places the exclusive end boundary on the higher `(row, col)` endpoint. Dragging backwards across soft-wrapped lines — or crossing back and forth across the anchor — keeps both endpoint cells highlighted and copied cleanly without changing link detection or click semantics.

In Settings → Chat, Ctrl-clicking an 889-byte OAuth URL wrapped across 11 rows opens the intact address, and dragging backwards across it copies all 889 bytes with zero line breaks:

![Settings sign-in wrapped link click and backward drag copy](https://land-feed.caketroll.cloud/m/SolenesInc/attn/26d9e8826e9eaf6b42f5b27f20deefbc22e189990724c19435693627b277c22c.gif)
