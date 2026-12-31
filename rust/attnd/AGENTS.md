# The daemon's crates

A change in one feature compiles that feature and links. A change in `state`,
`base` or `api` compiles every feature again, so they hold only what several
features use.

| Crate | Holds |
|---|---|
| `src/` (`attnd`) | The program: `main`, the start of the daemon, and the list of its features |
| `macros` | `#[methods]` and `#[interface]` |
| `state` | `Daemon` and the types it consists of |
| `base` | Types and functions that several features use and that call no feature |
| `api` | What each feature offers to the others, in `src/interfaces/`, and the shared code that calls it |
| every other folder | One feature |

`scripts/check-attnd-crates` refuses a feature that declares another one, a
shared crate over its size, and a shared crate that declares `attn-chats`.

## Calling another feature

A method of `Daemon` that another feature calls stands in the interface of the
feature that has it:

1. Write the method in its feature, in a `#[methods] impl Daemon` block.
2. Add its signature to `api/src/interfaces/<feature>.rs`.

The caller then writes `self.the_method(…)`. The types in the signature belong
in `base` or `state`.

`rust/clippy.toml` names a refused method by its path, so one that is in an
interface has two lines there: its trait `DaemonMethods` and the interface.

A function that is not a method of `Daemon` cannot be in an interface. Move it to
`base`, or make it a method.

## Methods in a new module

Rust lets only `state` give `Daemon` methods of its own. Elsewhere
`#[methods] impl Daemon` makes the trait `DaemonMethods` of that module, one for
each module and type. Name it in the `prelude.rs` of the crate, or callers get
"no method named …":

```rust
pub(crate) use crate::beds::DaemonMethods as _;
```

In `base` and `api` write `pub use`, because the features get those methods through
their preludes.

## Work that follows a saved change

Work that must follow a saved change is a job saved with it, and is safe to run
twice. A stop can come right after the save, and while the job runs.

`finalize_deleted_worktree` shows the shape: `finish_worktree_removal` saves the
change and its job in one transaction, and `follow` lets a command that answers
for the work wait until the job ends. A job that needs a home that is away
fails with `Failure::not_now`, which uses no attempt.

## Adding a feature

Copy the shape of a small one, such as `asks`:

1. Its folder with `Cargo.toml`, `src/lib.rs` and `src/prelude.rs`, a member in
   `rust/Cargo.toml`, a dependency in `rust/attnd/Cargo.toml`.
2. Both profile entries in `rust/Cargo.toml`, `release` and `public`. Without them
   the crate still builds, only slower or less optimized than the others.
3. When other features call it: `api/src/interfaces/<feature>.rs`, a field in
   `Interfaces`, `INTERFACE` in its `lib.rs`, and a line in `connect_features()`.
   The compiler refuses a feature that has a field and no line.
4. Its commands and steps in `daemon::features`, as the other features have them.

## Adding a command

Register it with `Features::catalog`, whose handler returns `CommandError`:

- `CommandError::usage`: the caller passed something wrong.
- `CommandError::refuse` with a `RefusalCode`: attn refuses, and the caller can
  act on the code. Declare a new code under the command's `errors:` in
  `internal/catalog/content/`.
- `CommandError::internal`: attn, its store or its machine failed. The caller
  sees `unclassified`, so never use it for a caller's mistake in a new command.

`catalog_legacy` serves only the commands in
`testdata/legacy_catalog_commands.txt`. `land` refuses a new name in that list,
so a legacy command that gets a new name moves to `Features::catalog`.

## Tests

These crates hold no tests. Test behavior through the daemon
(`internal/daemon`, `cmd/attnd`), or in the crate under `rust/` that has the
logic.
