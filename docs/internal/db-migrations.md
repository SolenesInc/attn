# Database migrations

Create migrations with `go run ./cmd/db-migrations new [--go] <slug>`
(run `go run ./cmd/db-migrations --help` for flags), then run
`make generate-schema`. Verify with `make check-migrations` and
`make check-schema`.

Data logic that SQL cannot express is written twice. `--go` creates the Go
migration, which `make generate-schema` runs to build the schema image that a new
home starts from. Write the same change in
`rust/attn-schema/src/migrations/migration_<version>_<slug>.rs` and list it in
`timestamped.rs` beside it: the daemon runs that one on every existing home.
`the_schema_image_holds_the_migrations_of_this_build` in `attn-schema` fails
until both have it.

## Rules

- **Merged migrations are immutable:** never edit, rename, or revert a merged
  migration, and never change the frozen legacy ladder or its reachable helpers
  and types (`make check-migrations` checks against `origin/main`).
- **Chats have no SQL migrations:** `internal/chatlog/migrations` is closed. It
  only brings a `chatlog.db` of an older attn up to date before the daemon
  converts it to a session file per chat. Each chat is a session file of
  tireless (SolenesInc/tireless), which brings its own stored form up to date
  when it opens the file. A new field of a chat goes in the session's
  documents, with a default for the files that lack it.
- **System SQLite compatibility:** write SQL that the system SQLite on every
  supported platform can read (it may be older than the SQLite bundled with the
  daemon; packaged-app checks exercise system SQLite).
- **Persisted fields on typed documents:** add a migration whenever you add a
  persisted field to a typed document (such as a seed), even when the SQL schema
  stays the same. Older builds decode the document into their own type and write
  back only known fields, silently erasing the new field; the migration forces
  older builds to refuse the database. Builds at v0.12.0 and older ignore the
  refusal, so state that must survive them lives in its own table (as
  `seed_waits` does). When no SQL change is needed, write `SELECT 1;` (an empty
  file does not load).
- **Backfill over permanent fallbacks:** when older rows can supply a new
  field's state, backfill them in a migration instead of keeping permanent
  runtime fallback logic. Test it in `attn-schema` against a database that
  `open_db_at_schema_version` made at the version before.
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
