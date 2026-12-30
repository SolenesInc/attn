A public release can be built for Linux on arm64 again. GitHub's machine ran out of memory on it twice, which stopped v0.19.0.

A public release of attn's daemon goes through link-time optimization, a last pass that shrinks the finished program. Since 27 December that pass was the full kind, which loads the whole daemon at once. On arm64 it needs about 26 GiB, and GitHub's machine has 16, so Linux killed the compiler. The pass is now the thin kind again, which works in smaller pieces.

Only the commit that prepares a release is built this way. That is why every pull request was green, and the fault showed only after the release was merged.

Measured on GitHub, on the release commit:

| Build | Peak memory | Compile time | Daemon on disk | All three programs, zipped |
|---|---|---|---|---|
| arm64, full | killed at 16 GiB | - | - | - |
| arm64, full, with 16 GB more swap | 26 GiB | 25 min | 108 MB | 60 MB |
| arm64, thin | 7 GiB | 11 min | 127 MB | 60 MB |
| amd64, full | 12 GiB | 19 min | 124 MB | 64 MB |
| amd64, thin | 6 GiB | 12 min | 141 MB | 63 MB |

The price is 17 to 19 MB more on disk; the download does not grow. An earlier measurement also found the daemon using 6% more CPU while 16 agents wrote at once. More swap would have kept the smaller program, but it takes twice as long and needs more room each time the daemon grows.

The command line program keeps the full kind. It is small, and its build used about 1 GiB. The Mac app's daemon is built with other settings and does not change.
