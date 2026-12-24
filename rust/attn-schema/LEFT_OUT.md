# Left out of rust/attn-schema

| Go | What happens in its place |
|---|---|
| The bodies of the migrations in `sqlite.go` and `migration_*.go` | An upgrade that needs one is refused before the backup and before any migration; a missing `machine.db` is created by then. SQL migrations run |
| `BackupNow` (`backup.go`), a method of the store | `rust/attn-store` calls `backup::copy_to_file` |
| `tableWrites`, `changeSignal` and the commit, rollback and update hooks (`sqlite.go`, `openMirrorDB`) | `rust/attn-store` installs its own on the connections that it opens |
| `loadMirrorState`, `wipeMirrorTx` (`mirror_db.go`) | `rust/attn-store` |
| `LatestMachineSchemaVersion`, `LatestMirrorSchemaVersion`, `OpenDB`, `migrateDB` | No path of the Go daemon reaches them |
| `GenerateSchemaImage` (`schema_image.go`) | `scripts/generate-schema` stays Go |
| The cache of replayed schema images (`schema_image.go`), which speeds up Go's tests | Each call replays |
| The branches of `storage_split.go` for a build without the split migration | None: every build has it |
