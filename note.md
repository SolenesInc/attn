Building `attnd` on a Mac no longer prints `ld: __eh_frame section too large (max 16MB)`. The cause is fixed; no linker message is hidden.

rustc asked for more unwind detail than Apple's compact format holds, so nearly every function got a second, bulky entry. `-Cforce-unwind-tables=no` in `rust/.cargo/config.toml` stops that for Apple silicon builds.

| attnd, release | Before | After |
|---|---|---|
| `__eh_frame` (`ld` warns from 16.8 MB) | 21.7 MB | 11.7 MB |
| File | 306 MB | 298 MB |

Catching a panic still works. Every Mac compiles the Rust workspace once more after this. The code of Linux builds does not change.
