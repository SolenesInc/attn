## Summary

Introduce `attn_git::checkout::LocalPath` for machine-verified local disk operations, type remaining non-protocol saved paths as `SavedPath`, add compile-fail doctests covering all three former `scripts/rust-saved-paths` bypasses, and delete `scripts/rust-saved-paths`.

## Verification

- **Compile-fail proofs (C5)**: 15/15 `compile_fail` doctests pass across `attn-git` (`LocalPath`, 6/6), `attn-harness` (`DirMissing`, 3/3), and `attn-protocol` (`SavedPath`, 3/3; `PathPresence`, 3/3).
- **Targeted tests (C6)**:
  - Rust: `attn-git --test checkout each_folder_is_admitted_or_refused_as_in_go`, `attn-foundation --test values the_foundations_answer_as_go_does`, `attn-store --test store load_runtime_record_reads_a_saved_runtime_bundle_in_one_load`
  - Go: 6 targeted worktree/reopen/continuation/outpost-isolation tests in `./internal/daemon` and 3 in `./cmd/attnd`
- **Checks**: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` on all 22 affected crates, `scripts/cargo-feature-drift rust`, `scripts/check-attnd-unit-tests`, `scripts/check-attnd-crates`, `silentdrops`, `rustguards`, and repo-wide grep confirming zero `rust-saved-paths` references remain.
- **Review**: Approved by Orchestrator (`caa575df-3fb3-4a69-a819-bc3991cfec43`) on seed `s-nmb98g` with C5 and C6 confirmed.
