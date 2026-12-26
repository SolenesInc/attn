# Library defaults beside Go's

Where the JSON and SQLite libraries of the two daemons differ, and the one place in `attn-rt` that makes Rust behave as Go. Every crate gets these through `attn-rt`, so none sets them again.

## SQLite

Go opens SQLite through mattn/go-sqlite3 3.53.4 with `sqliteDSN` (`internal/store/sqlite.go`). Rust opens it through rusqlite's bundled 3.55.0, in `db::open_connection`. `tests/sqlite.rs` reads 35 settings back from a Rust connection and compares them with `testdata/sqlite.json`, which `TestTheRustBaseIsToldHowGoOpensSQLite` writes from a Go connection.

| Setting | Go | rusqlite bundled | Set in |
| --- | --- | --- | --- |
| `foreign_keys` | off | on (`SQLITE_DEFAULT_FOREIGN_KEYS`) | `db::PRAGMAS` |
| `synchronous` | NORMAL, from the DSN | FULL in a WAL | `db::PRAGMAS` |
| `journal_mode` | WAL, from the DSN | DELETE | `db::PRAGMAS` |
| `busy_timeout` | 5000 ms, the driver's default | 5000 ms, rusqlite's default | `db::BUSY_TIMEOUT`, so that no library's default decides it |
| `attn_require_copy_applier`, `attn_home_setting` | on every connection | none | `db::register_functions` |
| A transaction that writes | `BEGIN IMMEDIATE`, from `_txlock=immediate` | `BEGIN DEFERRED` | `Database::write_then` |
| Prepared statements kept | 64 | 16 | not set: the cache is per connection and changes no answer |

`rust/.cargo/config.toml` builds Rust's SQLite as Go's is built in the two options that change what a statement costs: `SQLITE_DEFAULT_MEMSTATUS=0`, without which every allocation of every connection takes one lock, and no `SQLITE_ENABLE_STAT4`. `build.rs` refuses a build without them, such as one that Cargo starts outside `rust/`.

The other compile options differ too, and none changes an answer that attn's SQL gets. Go has `ENABLE_UPDATE_DELETE_LIMIT` and `OMIT_DEPRECATED`. Rust has `ENABLE_FTS5`, `ENABLE_DBSTAT_VTAB`, `ENABLE_COLUMN_METADATA`, `ENABLE_LOAD_EXTENSION`, `ENABLE_API_ARMOR`, `SOUNDEX` and `USE_URI`. No Go SQL uses `UPDATE` or `DELETE` with `LIMIT`, FTS5, `soundex` or `dbstat` (searched on 2026-12-23), and a statement that did would fail in Rust, not answer differently.

## JSON

Go reads and writes JSON with `encoding/json`, Rust with serde_json 1.0.154.

| Behaviour | Go | serde_json | Set in |
| --- | --- | --- | --- |
| A float with 17 digits | read exactly | rounded to a neighbour | the `float_roundtrip` feature in `Cargo.toml` |
| `null` in a field that is not a pointer | the zero value | refused | the `missing_as_zero` feature of `attn-protocol` in `Cargo.toml` |
| Bytes that are not UTF-8, half of a surrogate pair | U+FFFD | refused | `golang::tolerant_json` at the frame (`receive.rs`) |
| `1e999`, which no float64 holds | refused | accepted | `docstore::validate_body` for what is stored |
| `<`, `>`, `&`, U+2028, U+2029 when writing | escaped | written as they are | `golang::json` for what is stored |
| Keys of a map when writing | sorted | sorted, without the `preserve_order` feature | `Cargo.toml` leaves the feature off |
| A field the type does not have | ignored | ignored | nothing to set |
| Text after the value | refused | refused | nothing to set |
| A key that matches a field only when case is ignored, such as `ID` for `id` | read into the field | ignored | **not handled**: attn's clients write the exact names that the schema generates |
| A key twice in one object | the last one wins | refused for a struct, the last one wins for a `Value` | **not handled**: attn's clients write each key once |
| NaN or an infinity when writing | refused | written as `null` | **not handled**: no stored value is computed from a division |
