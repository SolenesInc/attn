## Why

Native app UI state across Worktrees ledger, launcher, sidebar role filters, and per-profile settings could leak or get stuck across profile switches, concurrent deletes, and rapid toggles.

## What changed

- **Worktree ledger state machine & profile isolation** (`ledger/worktrees/{mod,view}.rs`, `ledger/mod.rs`):
  - Unified scattered `notes`, `unsaved`, `losses`, `refresh`, and `error` maps into `RowState` and `StatusError`.
  - Tracked `selected_profile` continuously in `ledger::follow` (even while the Ledger is closed), resetting cached registry/previews/rows and bumping epochs across profile switches so background deletes/restores/discards never reread or cache another profile's recovery details.
  - Filtered live sessions shown per worktree to the selected profile on the local host, preserved in-flight `Preview::Reading`, invalidated completed previews after mutations, and cleared confirmations cleanly on Escape/row change/clean push.
- **Launcher busy/stalled delete & profile-scoped notices** (`launcher/{mod,view}.rs`, `shell.rs`, `picker/view.rs`):
  - Replaced split `busy: bool` + `starting: Option<Starting>` with `Busy::{Starting, Deleting}` so stalled outpost deletes show progress and can be dismissed.
  - Scoped launcher background error notices (`Window::notify_for_profile`) so errors from a dismissed delete/start neither appear in nor survive a switch to another profile.
  - Preserved `mod+backspace` editing on non-existing rows and avoided swallowing keys in modal picker view.
- **Per-profile settings & phone rules isolation** (`attn-client/src/store.rs`, `settings/{autosave,mod,phone_rules,desktop,agents}.rs`):
  - Tracked `Facts::profile_settings_ready` and stripped per-profile setting keys on `apply_arrangement` when switching profiles, emitting `Slices::SETTINGS` even when the replacement snapshot matches so profile controls stay deferred until the new profile's snapshot lands.
  - Scoped per-profile `autosave` fields (`notebook.root`, `pull_requests.own_comments`, `garden.tender_resume`, `phone_push.roles`, `phone_push.asks_always`) with `follow_profile`, `profile_epoch`, and explicit `SetSettingMessage.profile_id` so dirty drafts and late in-flight replies never cross profiles.
  - Fixed rapid multi-role toggles in `phone_rules` to read from `autosave` drafts.
- **Sidebar role filters** (`sidebar/{roles,queue_view,mod}.rs`):
  - Scoped stored sidebar role filters per profile (migrating legacy flat strings cleanly) and pruned stale filters against active roles.

## Verification

- `make check-native` (format, check, clippy `-D warnings`, native lint scripts): pass.
- `cargo test -p attn-client`: 4/4 pass.
- `cargo test -p attn-app --test wire -- settings:: ledger::worktrees launcher queue profile`: 369/369 pass on macOS and 369/369 pass with `RUNE_PLATFORM=linux`.
- Independent cross-provider review by Codex (`gpt-6.3-astra`): verified all Track F fixes and regression tests across macOS and Linux; the pre-existing untagged `SettingsUpdatedMessage` broadcast race (`ws_settings.go:268`) is tracked in the upcoming `main.tsp` protocol pass.
