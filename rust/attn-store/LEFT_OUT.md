# What this crate leaves out of internal/store

Each thing that Go has and this crate has not, with what happens in its place. A file that is not named here and not in `rust/converted.toml` is not converted yet.

## All files

- A store without a database, which keeps its rows in maps. Every store here has a home.db and a machine.db. `:memory:` opens, and one thread then serves everything.
- Go's tests one by one. `internal/rustvalues` prints what Go answers to `testdata/store.json`, and `tests/values.rs` plays the same calls. `internal/enginecompare` sends both stores made-up ones.
- The words of Go's JSON reader. What stands before them is the same, and the words are serde's.
- A write that takes no lock and runs beside a locked one. It takes no lock here either, and it waits for its turn on the writer's thread.

## home_store.go

- `BackupNow`. It comes with the file half of `backup.go`, from `attn-schema`. Nothing here makes a backup until then.
- What `Snapshot` does about secrets in the keychain. `secrets.go` is not converted, so the caller hands `snapshot` what carries them.
- A snapshot of a store in memory. It is refused, because the copy is made over a connection of its own.
- `HomeStore.DeleteSetting`, which nothing calls. `Store::delete_setting` deletes.

## machine_store.go

- Machine settings and the machine's identity in home.db, from before machine.db. `attn-schema` moves them when it opens the files.
- `ReloadSettings`. The settings in memory change with each write.

## mirror_store.go

- `legacyCopies`: copied settings in home.db's `copied_from` column, which the current schema has not.

## outpost_copy.go

- `transactWritingCopies`, for the migrations. `attn_rt::db::connect_writing_copies` is that.

## timestamps.go

- `formatStoredTime`. `attn_rt::golang::rfc3339` is that. The Rust file holds how the store reads and writes a moment that may be missing.

## session_monitor_cost.go

- Nothing.

## turn.go

- Nothing.
