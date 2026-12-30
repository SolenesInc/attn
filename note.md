Detach stdin (`</dev/null`) in `ui_quiet`'s captured `V=0` path so quiet steps never wait indefinitely on hidden interactive prompts (such as `npx` prompting to install an uncached `quicktype@26.0.0` during `make check-types` / `make generate-types`). Keep `V=1` and `ui_stream` attached to the terminal because their prompts are visible.

### Verification

- Added PTY `stdio` tests in `scripts/build-ui_test.sh` asserting `ui_quiet` detaches stdin (`notty`) at `V=0`, while `V=1` and `ui_stream` keep stdin attached to the terminal (`tty`). Confirmed the test failed before the fix and passes under both Homebrew bash and macOS `/bin/bash` 3.2.
- Verified `make check-types` on a real PTY (`stdin`/`stdout`/`stderr` on the PTY slave) with an empty `npm_config_cache` completes cleanly without hanging.
