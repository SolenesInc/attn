# The store's migrations and the outpost rekey are now in Rust

`rust/attn-schema` now runs every migration Go runs, legacy and written in Go, so the Rust daemon upgrades a home that any supported version left instead of refusing it. Nothing that ships uses it: the Go daemon calls none of this.

```mermaid
flowchart LR
  old[home.db or attn.db of an older version] --> go[Go store]
  old --> rust[rust/attn-schema]
  go --> a[tables, indexes, triggers, rows]
  rust --> b[tables, indexes, triggers, rows]
  a -- scripts/schema-compare: equal --- b
```

Measured with Go and Rust on copies of the same folders:

```
$ go run ./scripts/schema-compare -rust …/open_store
1040 scenarios, 0 differ
$ go run ./scripts/schema-compare -rust …/open_store -crash …/killat -points 60
690 scenarios, 0 differ
```

The second run kills Go or Rust on a call that changes a file, part way through an upgrade or the storage split, and lets both open what was left.

- When an upgrade fails, the Rust daemon writes `migration-failure.json` as Go does.
- `enginecompare` now expects the Rust daemon to upgrade the homes it used to refuse.
- `scripts/harnesslint/allow.txt` gains `scripts/schema-compare/`: its fixtures hold harness ids as stored data.
- Differences that remain, all on rows attn does not write, are in `rust/attn-schema/LEFT_OUT.md`.

**Not run on a Mac:** the hosted Mac runners did not take the job. A Mac run of the landed commit follows.
