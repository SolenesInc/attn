`make`, `make dev`, `make build`, `make build-app`, `make install`, and `make install-daemon` now print aligned, colored build and install rows instead of raw recipe echoes, repeated `codesign` lines, signing SHA-1 fingerprints, and `attnd update start` exit-3 refusals.

Here is what `make install INSTANCE=make-ui-check` prints on a TTY when the local build store is warm:

```text
Building attn 0.20.0 (make-ui-check, port 23756)
  attnd              cached
  attn               cached
  attn-pty-host      cached
  attn-app           cached
  attn-module-check  cached
  attn-cef-helper    cached
  bundle             native/target/staged/attn-make-ui-check.app

Installing attn (make-ui-check, port 23756)
  app                /Users/victor/Applications/attn-make-ui-check.app
```

Each build, package, and install script now shares the bash 3.2 UI library introduced in the prior slice (`scripts/lib/build-ui.sh`). `Makefile` sets `V=0` by default (hiding recipe echoes and `Entering/Leaving directory` noise, and exporting `ATTN_MAKE_UI=1` so build-store cache hits show as dim `cached` rows). Passing `V=1` restores full command traces, signing identities, `codesign` output, and outpost build log paths.

Two details preserve downstream behavior while cutting noise:

- Ad-hoc re-signing in `scripts/stamp-build/main.go` and bundle signing through `ui_codesign` capture output and print it only on non-zero exit or `V=1`, so macOS arm64 binaries stay valid without printing `replacing existing signature` on every build.
- `make install` redirects only stderr when calling `attnd update start --staged .` so stdout stays a real TTY for the fleet update view, dropping stderr only when the command exits 3 at `V=0` and printing it on real failures or `V=1`.

Outpost cross-builds run in the background with color forced off inside their log files (`dist/outpost/<arch>.log`), showing a live waiting line only if still running after the app finishes bundling, and printing the log path and tail if a cross-build fails. `docs/guide/reference/using-outposts.md` reflects the new outpost log behavior.

A separate commit resolves the real `python3` interpreter before overriding `HOME` in `scripts/rust-build-store_test.sh`, so the test no longer fails with a mise trust error when `python3` is a mise shim.
