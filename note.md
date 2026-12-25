Fixes three review bugs from the Machines tile river landing (`b970c11be`): keyboard navigation into unfolded process groups, river readings outside recorded time, and stale work or machine scopes.

## What changed

| Situation | Before | After |
| --- | --- | --- |
| Press **↓** from an unfolded group row onto its first process | The group folded back to 3 rows, so processes 4–50 could not be reached with **↑**/**↓** | The group stays unfolded while any of its processes is picked, matching the expanded request the tile already sends |
| Hover over **not recorded** or scrub before a machine's first sample | The heading and river names showed the first (or a future) reading and drew mouths for it | Readings outside recorded time return `0.0`, no future-only point enters the channel, and the empty channel reads **not recorded** |
| Scrub into the 2–10 s tail since a reachable machine's last 10 s load sample | Passing `live = None` left `ago` short of the right edge, dropping the machine to `0.0` | Reachable machines still bridge the tail with their live process reading when `to` is at or past the last sample |
| Scrub past an unreachable machine's last reading | **Last reading** showed a negative age such as `-300 s ago` | **Last reading** measures elapsed time from now, never negative |
| A scoped work loses its ink or a scoped machine leaves the home | The scope label and **Show all** vanished while the list stayed filtered and river streams stayed faded | The stale scope clears automatically so every machine and stream returns |

## Verification

- `native`: `make check-native` (fmt, check, clippy, native policy checks)
- `native/crates/attn-app`: `cargo test -p attn-app --test wire machines` (73 passed, including regression tests for all three fixes and the tail scrub case)
- `native/crates/attn-ui`: `cargo test -p attn-ui --test ui` (30 passed)
- Pre-landing review: `verify-tests` (no findings) and one adversarial reader (caught the 2–10 s tail scrub regression, fixed and covered by a regression assertion)
