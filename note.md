# The gate no longer risks passing on old code under mbx

mbx shares compiled crates between worktrees. It can put a crate back with its old file time, and Cargo decides by file times what to build again. After a build of one part, the next full build can then succeed with old code in it. The gate builds parts, and takes the `cargo` of the PATH.

The gate and the Rust build store now set `MBX_INCREMENTAL=1`, so Cargo keeps the compiler state of attn's own crates itself. The three machines already have this in mbx's config; the variable covers a machine without that file.

| Three small crates, no config file, 7 is right | The program prints |
|---|---|
| mbx, no variable | 1 |
| mbx, with the variable | 7 |
| A folder that is already wrong, built again with the variable | 7 |
| The same folder, built once more without it | 1 |
| Plain Cargo, with the variable | 7, and nothing is compiled again |
