Stored data may change again. The ban on migrations held while the Go daemon could still come back and read the same database; that daemon is deleted, so the check that refused a migration at the gate and in CI is deleted too.

```mermaid
flowchart LR
  N["db-migrations new"] --> S["SQL file"]
  N -- "--go, for what SQL cannot express" --> G["Go half + Rust half"]
  S --> I["make generate-schema: the image a new home starts from"]
  G --> I
  S --> D["The Rust daemon migrates an existing home, after a backup"]
  G --> D
```

**How a migration was tried.** One SQL migration and one code migration, with a debug daemon of this branch, each home in a folder of its own. The trial files are not in this change.

| Home | Before | After |
| --- | --- | --- |
| Copy of a home that the daemon made without them, with one seed | 397 migrations | 399, each ran once, backup written first, the seed still listed; a second start changed nothing |
| `attn.db` of a much older attn, from the test data | 274 | 399, backup written first, integrity ok |
| New home | none | 399, from the schema image |
| The migrated home, opened by a daemon without them | 399 | refused, and the message names the migration |

**New guard.** A code migration has two halves: Go writes the schema image, Rust migrates homes. `the_schema_image_holds_the_migrations_of_this_build` in `attn-schema` fails while one half is missing; it did in the trial.

**Second commit.** Comments and docs that sent a reader to deleted Go say what they mean without it. `scripts/measure-syncthing-idle.py` goes, because it read goroutine lists that only the Go daemon served.
