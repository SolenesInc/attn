Preserve ANSI terminal colors when `scripts/lib/rust-build-store.sh` invokes `kiln`.

## Why

`kiln_try_provide()` pipes `kiln` stderr through `tee` to parse the worker name (`Building on <worker>` / `Kept result of the same build on <worker>`) for the `rust-build-store:` summary line. Piping fd 2 into `tee` caused `kiln` to see a non-TTY stderr and strip all ANSI color codes.

## Change

- In `scripts/lib/rust-build-store.sh` (`kiln_try_provide`), inspect fd 2 and color env vars before the `tee` pipeline: when `${CARGO_TERM_COLOR:-auto} == auto`, `-t 2`, `NO_COLOR` is unset/empty, and `TERM != dumb`, pass `CARGO_TERM_COLOR=always` to `kiln` only.
- Audited other `rust-build-store.sh` / `kiln` callers (`Makefile`, `scripts/lib/kiln.sh`, `scripts/rust-cli.sh`, `scripts/build-app-instance.sh`, `scripts/test-go.sh`); none pipe stderr in interactive use.
- Added PTY and non-TTY/opt-out regression tests in `scripts/rust-build-store_test.sh`.

## Verification

- `bash scripts/rust-build-store_test.sh` → `rust build store: OK` (covers PTY unset/`auto` with ANSI-colored `Kept` and `Building` worker extraction, non-TTY, `CARGO_TERM_COLOR=never`, `NO_COLOR=1`, `TERM=dumb`).
- Real-PTY smoke against `~/.local/kiln/bin/kiln` with isolated `XDG_CACHE_HOME`:
  - PTY `Building` and `Kept` runs both preserved ANSI escapes (`\x1b[1m\x1b[92mBuilding\x1b[0m`, `\x1b[1m\x1b[92mKept\x1b[0m`) and printed `rust-build-store: attn for x86_64-unknown-linux-gnu was compiled/ready on kiln (ai-sandbox)`.
  - Non-TTY run stayed colorless (`has_ansi=False`).
- Pre-landing review: adversarial reader (no findings), `verify-tests` (fixed PTY drain-on-exit race in `run_with_pty_stderr`).
