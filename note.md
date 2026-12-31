Raises `attnx-kernel` and `attnx-storage-tests` from `cafde11` (schema 1) to `SolenesInc/attnx@57fb364` (schema 3) so attn's chat sessions run on the current kernel.

## One-way upgrade and refusal flow

Migrations 2 and 3 run inside a single SQLite transaction per chat file. Open chats migrate on daemon startup; closed chats stay at schema 1 until opened or until `Sessions::find_holders` runs once (reached when resuming a conversation, reopening/reloading an existing session, a terminal agent hook reporting its conversation, or the session monitor observing one).

```mermaid
flowchart LR
    S1["Schema 1 chat (.db)"] -->|"Open chat on startup"| M["Single SQLite tx: migrations 2 & 3"]
    S1 -->|"Closed chat: first find_holders or open"| M
    M --> S3["Schema 3 chat (.db)"]
    M -.->|"SIGKILL or disk full"| RB["Rolls back cleanly to schema 1"]
    S3 -->|"Older attn (v0.20.0 / prior main)"| R1["StorageFailed: this attnx reads schema 1, not 3 (rows unchanged)"]
    S4["Newer schema (> 3)"] -->|"This build and later"| R2["StorageFailed: A newer version of attn wrote this chat. Update attn to open it. (rows unchanged)"]
```

When a damaged, disk-full, or newer-schema file is encountered during `Sessions::find_holders`, the error is logged, the remaining chats continue migrating, and opening the broken chat shows `StorageFailed`.

## Measured migration time (release build, Linux, `taskset -c 0-3`)

Fresh warmed copies, 10 runs per size (single chat) and 5 runs for 200 small chats:

| Workload | `NEW` first open (`1 -> 3`) | `NEW` already schema 3 | `origin/main` (`1 -> 1`) |
| --- | --- | --- | --- |
| Small chat (180 KB) | med 3.30 ms (`migration_only` 3.52 ms) | med 1.67 ms | — |
| Large chat (21.8 MB, 5,198 entries) | med 26.32 ms (`migration_only` 7.24 ms) | med 25.27 ms | — |
| 10x large chat (216.6 MB, 52,276 entries) | med 467.74 ms (`migration_only` 19.59 ms) | med 469.13 ms | — |
| `find_holders` across 200 small chats (131 KB each) | med 839.2 ms (open-chat commit wait 839.5 ms) | med 166.0 ms (wait 167.5 ms) | med 155.9 ms (wait 158.7 ms) |

## Verification and review

- **End-to-end upgrade proofs**: Verified `v0.20.0 (64f96e6800) -> NEW`, pre-`s-zhmf5b` `main (00b0e31e80) -> NEW`, and `origin/main (9390e40a96) -> NEW` across 7 chat shapes (branches, compaction, attachments, failed/stopped runs, waiting messages, pending stop, open harness pick, open permission-mode pick, repeated request IDs, post-migration sends/go-back, restarts), mixed homes, mid-migration `SIGKILL` / `SQLITE_FULL` / `RLIMIT_FSIZE`, failure classification matrix, and isolated-instance `find_holders` upgrade of closed `v0.20.0` chats.
- **Targeted tests & linters**: `attn-harness` kernel SQL + 34 `attnx-storage-tests` cases, 3 new/updated `chat_sessions` regression tests (`v0.20.0` fixture, newer-schema row/WAL preservation, `find_holders` isolation), `cargo clippy --locked -p attn-harness --all-targets -- -D warnings`, and `make lint-harness`.
- **Review**: Dedicated Reviewer delegate audited `9390e40a96..5cd0884a8a` and confirmed `C7` (`verify-harness`, `verify-tests`). A test-assertion gap in `a_damaged_or_newer_chat_during_holding_check_does_not_stop_other_chats_from_migrating` was fixed in `5cd0884a8a` and approved.
