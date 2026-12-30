`attnd update start` now shows a live, in-place colored fleet status view on a TTY and falls back to strictly ordered append-only milestones when piped, in CI, or with `V=1`. `attnd update status` uses the same 18-column machine layout, plain-English phase labels, and 16-color ANSI palette without changing `update status --json` or exit codes (`0`, `1`, `2`, `3`).

Previously, polling the daemon every 250 ms printed `Update run: <phase>` before iterating machine rows, so an outpost finishing staging in the same poll as the daemon moved to `applying` printed after the new phase header. Output also showed raw `home_restarted`, awkward `{role:<11}` padding, and double colons like `staging: connecting`.

Before (non-TTY / TTY alike):

```text
Update run: staging
  outpost     lynx: staging: sending
  outpost     oma: staging: verifying
Update run: applying
  outpost     lynx: staged
  outpost     oma: staged
Update run: home_restarted
Update run: outposts
  outpost     lynx: done
Update run: done
attn is now running 0.20.0.
```

After, on a TTY (`V=0`, `TERM != dumb`), the header and rows update in place using visual-row-aware cursor-up redraws (`\r\x1b[<rows>A\x1b[J`, skipping unchanged polls so nothing flickers) and settle cleanly:

```text
Updating fleet to 0.20.0
  home               restarted
  ai-sandbox         done
  lynx               done
  oma                done
attn is now running 0.20.0.
```

After, when piped or in CI (strictly ordered append-only milestones; `V=1` adds transient `connecting…`/`sending…`/`verifying…`/`switching…` sub-steps):

```text
Updating fleet to 0.20.0
  Staging outposts (ai-sandbox, lynx, oma)
    lynx             staged
    oma              staged
    ai-sandbox       staged
  Restarting home
    home             running 0.20.0
  Switching outposts (ai-sandbox, lynx, oma)
    lynx             done
    oma              done
    ai-sandbox       done
attn is now running 0.20.0.
```

The display logic (`Style`, `FollowView`, `status_text`, and terminal-width visual row counting) lives in `attn-links::selfupdate::display` so pure unit tests run there while `attnd-commands` stays free of unit tests (`scripts/check-attnd-unit-tests`) and keeps polling, I/O, and exit-code handling in `rust/attnd/commands/src/update.rs`. Color follows `ATTN_COLOR`, `NO_COLOR`, `CLICOLOR`, `CLICOLOR_FORCE`, `TERM=dumb`, and `stdout` TTY detection, matching the shared 6-role 16-color SGR palette used by the `make` UI work.

```mermaid
flowchart LR
    Poll[Daemon UpdateRun poll] --> Kind{TTY and V=0 and TERM!=dumb?}
    Kind -- Yes --> Frame[Build header + home + machine rows]
    Frame --> Diff{Changed?}
    Diff -- No --> Skip[No redraw]
    Diff -- Yes --> Draw[Cursor up by wrapped visual rows + clear + draw]
    Kind -- No --> Part[Partition changed rows]
    Part --> Pre[Flush staging completions: staged/skipped/failed]
    Pre --> Home[Announce Restarting home + running ver]
    Home --> Post[Announce Switching outposts + flush switching/done/failed]
```
