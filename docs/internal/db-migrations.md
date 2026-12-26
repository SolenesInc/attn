# Database migrations

Until the Go daemon is deleted, add no migration, as `AGENTS.md` says.

Create migrations with `go run ./cmd/db-migrations new [--go | --chatlog] <slug>`
(run `go run ./cmd/db-migrations --help` for flags). Use `--go` only for data
logic SQL cannot express. Verify with `make check-migrations` and
`make check-schema` (not needed for `--chatlog`, which has no schema image).

## Rules

- **Merged migrations are immutable:** never edit, rename, or revert a merged
  migration, and never change the frozen legacy ladder or its reachable helpers
  and types (`make check-migrations` checks both `attn.db` and `chatlog.db`
  migrations against `origin/main`).
- **System SQLite compatibility:** write SQL that the system SQLite on every
  supported platform can read (it may be older than the SQLite bundled with the
  Go driver; packaged-app checks exercise system SQLite).
- **Persisted fields on typed documents:** add a migration whenever you add a
  persisted field to a typed document (such as a seed), even when the SQL schema
  stays the same. Older builds decode the document into their own type and write
  back only known fields, silently erasing the new field; the migration forces
  older builds to refuse the database. Builds at v0.12.0 and older ignore the
  refusal, so state that must survive them lives in its own table (as
  `seed_waits` does). When no SQL change is needed, write `SELECT 1;` (an empty
  file does not load).
- **Backfill over permanent fallbacks:** when older rows can supply a new
  field's state, backfill them in a Go migration instead of keeping permanent
  runtime fallback logic. Test against a pre-migration database with
  `newStoreAtVersion` or `OpenDBAtSchemaVersion`.
- **Rolling upgrade floor:** migration tests cover recent releases (currently
  `v0.15.0`, roughly three minor releases or 30 days) plus the schema image
  checks. Build older upgrade checks from static `testdata/` snapshots rather
  than compiling historical commits.
- **Rebase conflicts:** a `schema.sql` conflict means another change touched the
  same table—read both migrations, verify yours on top of theirs (re-timestamp
  if order matters), and run `make generate-schema`. A `schema.sqlite.gz`
  conflict comes with any concurrent migration; re-run `make generate-schema`.
- **Outpost copies:** a migration runs on every matching row, including
  read-only home copies on outposts; the home runs the same migration so copies
  stay in step.
- **Table edits & text indexes:** prefer `ALTER TABLE` to rebuilding a table;
  when rebuilding, copy columns from the live table rather than a hard-coded
  list. A migration that rewrites indexed document text or metadata must rebuild
  that collection's text index.
- Delete and recreate a dev database that behaves oddly after switching
  branches.
