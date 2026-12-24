A home.db that the Rust daemon makes on a fresh folder now matches Go's, row for row, for everything the Rust daemon converts. Before, its Home desktop had no layout and every migration kept the 1970 time of the schema image. Go never repaired either one, because every migration is already marked applied.

Both daemons make a fresh home.db by copying a migrated schema image and then stamping it with the new home's own identity. Go stamps five things. The Rust daemon stamped three of them and missed the Home layout and the migration times:

| Stamped when the image is copied | Go | Rust before | Rust now |
|---|---|---|---|
| profile and desktop ids, created times | yes | yes | yes |
| the self machine's id, name, added time | yes | yes | yes |
| `schema_migrations.applied_at` | now | 1970 | now |
| Home desktop `tree_json` | Go's Home layout | empty | Go's Home layout |

The Rust daemon reads the layout from `rust/attnd/testdata/home_tree.json`. A Go test fails whenever that file and `profiles.HomeTree()` differ, so the two cannot drift apart.

A new comparer test starts each daemon once on a fresh folder and compares every row of every table of home.db and machine.db, with ids, times and the host name replaced. Rows that Go's start writes through features the Rust daemon does not convert yet (crew, scheduled jobs, the notebook, garden collections) are named table by table, with the feature that writes them, and each line is removed when its feature converts. Without either fix, the test fails.
