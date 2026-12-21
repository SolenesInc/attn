Fix 8 regressions introduced by the Stage 2 profile-isolation commits (`98e317b45..879f4dbec`) that broke 28 daemon/attnd tests and the macOS `NATIVE-QUICK-CAPTURE` teardown:

- Nil-check `att == nil` in `requireAttachmentInProfile` to prevent a nil-pointer panic on missing attachments.
- Preserve non-oracle error messages for cross-profile artifacts (`no artifact <id>`), `pull_request_created` (`unknown session <id>`), and `snooze_turn`/`wake_turn` (`unknown live session <id>`).
- Track local `worktreeCreators` on worktree creation (cleaned on profile deletion), fall back to `repoOwnerProfiles(MainRepo)` and single-profile delivery so worktree broadcasts reach owning profiles without leaking across profiles.
- Keep unscoped `worktree_list` on enrolled outposts from binding to the outpost's stale local default profile, and broadcast `tasks_changed` on enrolled outposts.
- Resolve candidate `session_title` task ownership from live monitors (`monitorProfileOwner`) before the candidate session is stored.
- Preserve per-profile `TraceTotal` counts in `supportInputTraceRing`, allow `!m.Runs` view/module script teardown reports after profile switch, and update `scenario-native-quick-capture.mjs` teardown from blocked `doc delete core/crew` to `crew retire`.
