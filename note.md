Nightlies now ship a much smaller Mac app. Its `attnd` is built with the Cargo profile `public`, as on Linux.

| | Nightly of 31 Dec | Rehearsal of this change |
| --- | --- | --- |
| `attnd` | 374 MB | 144 MB |
| Mac update | 347 MB | 289 MB |
| `attnd` compile job | 9 min 43 s | 12 min 19 s |

`release` is meant for fast local rebuilds. `public` was ruled out because GitHub's Mac is too slow for it, but ARM Linux machines compile the nightly's Mac programs now.

- **Speed:** `daemonperf` found no slowdown beyond noise, and the first start of a fresh copy takes half as long. An `attnd` busy with many agents was not measured.
- **Trade-off:** crash reports of a nightly's Mac `attnd` lose their function names, as on Linux.
- **Unchanged:** a full release still builds the Mac's `attnd` with `release`, and so does `make`.

Rehearsal: https://github.com/SolenesInc/attn/actions/runs/52946280149
