attn can now open, create, split and back up its database files in Rust (`rust/attn-schema`), as the Go store does. Nothing that ships calls it yet.

- The migrations are not in this landing. An upgrade that needs one written in code is refused before the backup; SQL ones run. They land next.
- `rust/attn-store` (seed `s-4twy2z`) is what will use it.
- `scripts/schema-compare` runs Go and Rust on copies of a folder and compares every file, table and row.
- **The Mac run of these tests has not happened**: GitHub had no Mac runner for more than 30 minutes. A run is queued, and what it finds gets fixed next.

```mermaid
flowchart LR
  store[attn-store, later] --> schema[attn-schema] --> rt[attn-rt databases]
  compare[schema-compare] --> schema
  compare --> go[Go internal/store]
```
