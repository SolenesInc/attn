## Why

- `SettingsUpdatedMessage` carried no `profile_id`, allowing a delayed settings broadcast from a previous profile to overwrite or unlock the new profile's settings after a profile switch.
- Multiple saved worktrees sharing a path could not be independently restored or discarded over the wire, and collided by path key in the native worktrees ledger.
- On outposts, `worktreeAccess` and `previewWorktreeRemovals` read home-only session/seed tables locally, causing false "added outside attn" verdicts and missing cross-profile access enforcement.
- Preview used stale registry branches for seed matching and presentation, walked disk sizes without respecting cancellation, retained `eligibleAt` on `low_space` promotions, and missed active claims or unsettled saves; pinned worktrees still reported `next_check_at`; restore/discard/keep used `context.Background()`.
- `tenderResumeLedger` permanent blocks lived only in memory, causing duplicate seed notes and critical notifications after a daemon restart.

## What changed

- **Profile-tagged settings snapshots (`main.tsp`, `ws_settings.go`, `profiles.go`, `attn-client/src/{link,store}.rs`):** added `profile_id` to `SettingsUpdatedMessage` and rejected mismatched snapshots in `attn-client` before mutating `facts.settings` or marking `profile_settings_ready`.
- **Generation-addressed saved worktrees & CLI/UI polish (`main.tsp`, `worktree_recovery.go`, `worktree_saved.go`, `session_reopen_machine.go`, `ledger/worktrees/{mod,view}.rs`, `cli/attn/src/commands/worktree.rs`, `docs/guide/reference/sessions.md`):**
  - Added `SavedWorktree.generation` and optional `generation` on `WorktreeRestoreMessage`/`WorktreeDiscardMessage`.
  - Under the restore path claim, `prepareRestorePathClaimed` refuses restoration while any generation at that path is awaiting startup settlement or still `saving`, and normalizes all interrupted `restoring` generations once the path is missing (covering both `restoreWorktree` and direct `recreateReopenHere` session resume).
  - Keyed native ledger saved rows by `generation`, rendered porcelain status blanks visibly (`·`), added `--generation` flags/hints to CLI `restore`/`discard`, stopped `worktree log` accepting `--profile`, and formatted preview reclaimable sizes with `format_bytes`.
- **Home-routed `worktree_work` RPC (`main.tsp`, `worktree_work.go`, `worktree_recovery.go`, `worktree_removal_preview.go`, `worktree_sweep.go`):** outposts query the home over `d.router()` for session directory uses, live sessions, and seed executions, unifying `worktreeAccess` and removal preview across home and outposts.
- **Preview, policy, registry & context threading (`worktree_removal_preview.go`, `worktree_removal_policy.go`, `worktree_registry.go`, `worktree_recovery.go`, `worktree_saved.go`, `worktree_surface.go`):** read live Git branches before matching seed executions, thread `ctx` into `reclaimableBytes`, hold active claims and unsettled saves in preview, clear `eligibleAt` on `low_space`, omit `next_check_at` for pinned worktrees, and run restore/discard/keep under connection/lifetime contexts while detaching client-disconnect cancellation once mutation/verification starts (`WithoutCancel`).
- **Persisted `tenderResumeLedger` blocks (`internal/store/migrations/1797463501646245_seed_wait_resume_blocked.sql`, `seed_waits.go`, `tender_resume.go`):** persisted permanent resume blocks in `seed_waits.resume_blocked_reason` so daemon restarts preserve blocked state without duplicating seed notes or critical notifications.

## Verification

- `make check-types`, `make check-migrations`, `make check-schema`, `make lint-go`, `make check-native`, `make check-cli`: pass.
- Targeted Go `-race` tests across `internal/daemon` (141 existing + 4 new regression tests for startup-settle protection, interrupted-restore normalization on direct resume & explicit restore, disconnect-during-restore, outpost branch-switch preview, and restart-safe tender resume blocks) and full `internal/store`: pass.
- `cargo test -p attn-client` (4/4), `cargo test -p attn-app --test wire -- ledger::worktrees settings` (212/212 on macOS and 212/212 with `RUNE_PLATFORM=linux`), and `cargo test -p attn`: pass.
- Independent cross-provider review by Codex (`gpt-6.3-astra`, `reasoningEffort: high`): caught 1 P0 and 4 P1s across two passes, all fixed and re-verified — final verdict **APPROVED — no P0/P1 findings**.
