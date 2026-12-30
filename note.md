Extend `V=0`/`V=1` and `scripts/lib/build-ui.sh` conventions across all remaining `Makefile` targets (codegen, schema, lint, checks, tests, and tooling) so every target speaks the same 6-role ANSI 16-color, 18-column visual language.

### What changed

- Added `ui_stream` / `ui_stream_in` in `scripts/lib/build-ui.sh` (pure bash 3.2) so streaming tools (`cargo clippy`, `cargo test`, `go test`, `pnpm run check`, `blood`) stay attached directly to the TTY with live progress and tool colors untouched while emitting an aligned `ok · Ns` / `failed (exit N)` row.
- Wired all remaining `Makefile` targets with `$(Q)`, `$(MAKE_QUIET)`, `ui_section` headers, `ui_quiet` for fast plumbing/lint steps (dumping full output on failure or `V=1`), and colored `✓`/`✗` rows in `test-scripts` (full passing logs on `V=1`, full log + red `✗` on failure).
- Preserved all `refuse-full-list` guards (extending `scripts/refuse-full-list_test.sh` to cover `mac-checks`) and added `scripts/makefile-ui_test.sh` covering `V=0` vs `V=1`, PTY color vs `NO_COLOR=1`/pipe, TTY attachment for streaming tools, and failure diagnostic preservation.

### Sample output (`V=0`, PTY)

```text
Checking types
  attnd-linked       cached
  surfacegen         ok · 1s
  protocol-schema    ok · 1s
  cligen             ok · 0s
  home-gateway       ok · 1s
  chat-rows          ok · 1s
  diff               ok · 0s

Linting Go
  staticcheck        ok · 1s
  testlint           ok · 0s
  import-guards      ok · 1s

Testing scripts (3)
  ✓ build-ui_test.sh          · 1s
  ✓ makefile-ui_test.sh       · 2s
  ✓ refuse-full-list_test.sh  · 1s
```

### Verification

- `bash scripts/makefile-ui_test.sh`, `bash scripts/build-ui_test.sh`, `bash scripts/refuse-full-list_test.sh` (also under macOS `/bin/bash` 3.2)
- Real-PTY runs of `make check-schema`, `make check-types`, `make lint-go`, `make check-cli`, and `make test-scripts SCRIPT_TESTS=scripts/build-ui_test.sh` across `V=0`, `NO_COLOR=1`, `V=1`, and failure paths.
- Pre-landing review: adversarial reader (1 P1 fixed: `lint-go` `import-guards` now runs in a child `bash -euo pipefail -c` so `go list` failures cannot be swallowed) and `verify-tests` (3 findings fixed: `ui_stream_in` `&&` guard, deduplicated `refuse-full-list` coverage into `refuse-full-list_test.sh`, hermetic `$work/repo` stub for `check-home-gateway-compat`).
