Fixes three P1 bugs found in review pass 280 (`s-zg6wva`) for phone session files and comments:

- **`b64c473`:** `open_session_file` only runs `refuse_link_outside` when `opened.at` is `Address::Path`, so synced Notebook files named by an outpost session (resolved to `Address::NotebookFile` and opened via `open_held` with empty `info.resolved`) open cleanly instead of failing with a false "update attn" error. `refuse_link_outside` also matches `info.last_link == info.path` for symlinks falling through to `Address::Path`.
- **`841fda6`:** `is_missing_here` in `recent_files.rs` treats any path whose metadata is not a regular file as missing (`!fs.metadata(looked).is_ok_and(|info| info.is_file())`), matching the home's check so outpost `session_files` stops recording and listing folders.
- **`ec0ebfd`:** `session_comment_receiver` checks `self.store.session` and `reads_inbox_doorbells`, returning `Err` for closed or shell sessions so `file_comments` reports `no_receiver` and `file_comment` refuses instead of accepting and stranding comments in an unnotified shell inbox.

### Verification

- `./scripts/test-go.sh --packages -v -race -count=1 -run '^TestAPhonesCommentOnASessionsFileReachesThatSession$' ./internal/daemon` — PASS (2.61s)
- `./scripts/test-go.sh --packages -v -race -count=1 -run '^TestAPhoneOpensAFileOfAnOutpostsChatAndOnlyItsKeptCopyWhileTheOutpostIsAway$' ./cmd/attnd` — PASS (9.35s)
- `./scripts/test-go.sh --packages -v -race -count=1 -run '^TestAPhoneListsAndOpensTheFilesThatASessionShowedAndNoOthers$' ./internal/daemon` — PASS (2.16s)

### Pre-landing review

- Adversarial reader: no findings.
- `verify-tests`: flagged writing `plan.md` to both home and outpost Notebook copies concurrently while Notebook Sync is active; fixed in `68b5111c9c` (folded into `1d0e4afbca`) by writing `plan.md` to home's Notebook before start so Notebook Sync delivers it cleanly.
