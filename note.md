Every landing that changes a file which the Rust crates embed now builds the Rust, whatever the file is called.

Some hours ago the rule for this became a list of file endings. The list had no `.toml`, `.png`, `.ts` or `.tsx`, so a landing that changed only a built-in module's `module.toml` or logo, or the Claude mod, skipped the build. The rule now takes every file under `internal/` that is not Go, and `pty-host/`, which the Rust tests build. Over the last 14 days it adds `make check-rust` (31 s) to about 14 landings a day.
