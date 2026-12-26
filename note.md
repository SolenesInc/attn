A landing's scenarios no longer lose their machine to a compiler that runs out of memory.

`land` runs the scenarios a change touches on a warm Linux machine with 16 GB of memory. That machine compiled attn's daemon the way a release does. One compiler process then took up to 15.7 GB, and the kernel stopped it six times on 26 December. Each time `land` ran the same scenarios again on GitHub, without saying why.

The machine now builds the debug daemon, as GitHub's own acceptance build already does. Three builds there, each followed by one scenario:

| Build | Daemon build | Whole run | Largest compiler process | Least free memory |
|---|---|---|---|---|
| Release daemon, before | killed | none | 15.7 GB | none |
| Debug, no debug build there before | 3 min 28 s | 8 min 5 s | 9.1 GB | 6.8 GB |
| Debug, after a change in the daemon | 2 min 35 s | 3 min 41 s | 8.9 GB | 6.8 GB |
| Debug, after a change in its base crate | 2 min 48 s | 3 min 51 s | 9.2 GB | 6.8 GB |

The kernel stopped nothing, and the scenario passed each time.

If a compiler is killed there anyway, `land` now names it:

```text
land: scenario native-row-overview did not finish on landing-runner, because a compiler was killed there, most likely for lack of memory, so it runs again on CI's Linux, and that run decides.
```

To measure speed on such a machine, set `ATTN_RUST_ATTND_PROFILE=release` and pick one with more memory. The Windows test machine keeps the release daemon.
