# Left out of rust/attn-schema

| Go | What happens in its place |
|---|---|
| `BackupNow` (`backup.go`), a method of the store | `HomeStore::backup_now` of `rust/attn-store` calls `backup::take`, which does all of it but the connection |
| `tableWrites`, `changeSignal` and the commit, rollback and update hooks (`sqlite.go`, `openMirrorDB`) | `rust/attn-store` installs its own on the connections that it opens |
| `loadMirrorState`, `wipeMirrorTx` (`mirror_db.go`) | `rust/attn-store` |
| `LatestMachineSchemaVersion`, `LatestMirrorSchemaVersion`, `OpenDB`, `migrateDB` | No path of the Go daemon reaches them |
| `GenerateSchemaImage` (`schema_image.go`) | `scripts/generate-schema` stays Go |
| The cache of replayed schema images (`schema_image.go`), which speeds up Go's tests | Each call replays |
| The branches of `storage_split.go` for a build without the split migration | None: every build has it |
| The slice elements that `json.Unmarshal` keeps when one object holds the same array key a third time (`layouttree.DecodeLayout`) | The last array is read on its own. Only an edit by hand writes such a layout |
| Notebook roots and file activity paths whose bytes are not UTF-8 (`migration_1796690550440126`) | Each bad byte is read as U+FFFD, so two such names can look like one and a row can take a profile Go leaves empty |
| The rest of `profile_migration.go`, which the store's methods call | `rust/attn-store` |
