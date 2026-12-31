Opening long chats on desktop and mobile now responds over an order of magnitude faster—typically tens of milliseconds instead of hundreds of milliseconds to seconds—whether the chat has been evicted from memory, sits under heavy concurrent agent writes, or contains thousands of messages and tool calls.

### Why long chats were slow

Opening a chat that was not already warm in memory triggered four compounding bottlenecks in the daemon, plus quadratic or full-scan work on both clients:

1. **Bloated mapper checkpoints**: Each tool round replaced the session's ~85 KB mapper state document while keeping up to 256 historical deltas (15–22 MB per session), and opening any chat loaded that full history even when only reading timeline rows.
2. **Full entry scans and N+1 SQLite reads**: Loading a session read and parsed every raw JSON entry payload to rebuild its timeline tree, then opening a chat view ran 14 sequential round trips across the shared `chat-sessions` thread and fetched all past `End` and `Notice` entries.
3. **Projecting then discarding folded work**: Older pages fetched and serialized every tool call in SQLite before collapsing ~90% of them into folded work summaries.
4. **Client-side scans**: Desktop shifted `Vec` buffers on every older-page prepend (`O(N^2)`), linearly scanned the full garden for each seed mention, scanned rows when idle, and compacted every turn's markdown for the minimap. Mobile ran full `mdast` + GFM parsing across every off-screen row mentioning `"mermaid"` and linearly scanned seeds and sessions for mentions.

### How chat loading works now

The diagram below compares the old and new paths when opening an evicted chat and loading older pages.

```mermaid
flowchart LR
  subgraph Before
    B1[Open chat] --> B2[Load 15-22 MB mapper deltas + scan all raw entry JSON]
    B2 --> B3[14 round trips + fetch all End/Notice entries]
    B3 --> B4[Fetch every call row then fold away 90%]
  end
  subgraph After
    A1[Open chat] --> A2[Read compact chat_row_index_v1 + skip lazy mapper state]
    A2 --> A3[1 round trip: plan window & stats from in-memory EntryMeta]
    A3 --> A4[Batch-fetch only surviving un-folded rows]
  end
```

- **Daemon storage and timeline**: Mapper state (`chat.mapper`) now checkpoints on replace (`MAPPER_WHOLE_AFTER = 0`) and loads lazily only when an agent reads or writes it. A self-healing per-session SQLite table (`chat_row_index_v1`) caches compact row metadata (`EntryMeta`) populated incrementally on run end and backfilled on legacy opens without mutating read-only snapshots. Opening a chat (`View::open`) now plans tokens, context, compaction, stops, and the initial window in one round trip, and `timeline::read_rows` computes folded work and turn rows from metadata before batch-fetching only the surviving un-folded rows.
- **Desktop client**: Older-page buffers use `VecDeque` (`O(page)` front pushes), garden lookups use a lazy per-profile `OnceLock<HashMap>`, idle chats skip live-call scans, and the minimap compacts markdown only for the ~80 sampled ticks.
- **Mobile client**: A CommonMark-matched top-level fence scanner (`mermaidBlocksIn`, falling back to `parseMarkdown` on CRLF, indented/nested, or unclosed fences) cached per row and view replaces full off-screen markdown parsing; timeline row projection and mention lookup tables (`garden`, `sessions`, `forBots`) are memoized via `WeakMap`s; markdown inline effect scanning runs in one pass.

### Boundaries and trade-offs

- `chat_row_index_v1` is a pure derived cache. If writing the index fails after a kernel commit succeeds, the commit stays durable and the pending rows retry on the next commit or catch up automatically on reopen from `entries WHERE id > max_indexed`.
- Pre-existing sessions without `chat_row_index_v1` pay one backfill scan on their first writable open; subsequent opens read only the compact index. Read-only inspection (`rows_in_session`) never creates or modifies the table.
- Level-7 raw deflate of large uncompressed JSON payloads (~1.75 MB across 7 pages of a 15,000-entry chat) remains the next floor on full-history reads (~11–15 ms).

### Measured results

Measured in `--release` on `oma` (Linux x86_64) against read-only copies of real production chats and a synthetic 15,000-entry chat (61.4 MB, 750 turns, 3,001 projected rows, 7 older pages), with 100% byte-for-byte wire JSON parity across all 5 saved baseline bundles (`0` errors).

**Daemon (`n=3` cold OS cache via `POSIX_FADV_DONTNEED` and 4-writer contention; `n=5` warm):**

| Workload | Metric | Before (`1ae70d3744`) | After | Speedup |
| --- | --- | ---: | ---: | ---: |
| `synth-xl-15000` (61.4 MB, 14,250 entries) | Cold OS cache `cold_open` | 392.1 ms `[389.2..430.5]` | 28.5 ms `[27.5..65.3]` | 13.8× |
| `synth-xl-15000` | Cold OS cache first frame (`ff_cold`) | 477.0 ms `[425.9..656.9]` | 33.7 ms `[30.9..47.2]` | 14.2× |
| `synth-xl-15000` | 4-writer contended `cold_open` | 724.3 ms max | 30.2 ms `[27.6..31.8]` | 24.0× |
| `synth-xl-15000` | Warm first frame (`ff_warm`) | 7.8 ms | 1.3–1.7 ms `[1.2..2.2]` | 4.6–6.0× |
| `synth-xl-15000` | Warm all 7 pages (`all_pages`) | 147.0 ms | 38.0 ms `[34.2..155.7]` | 3.9× |
| `9095fe94` (real, 2,703 entries -> 199 rows) | Cold `cold_open` | 191.8 ms (run 0) | 8.7 ms `[8.0..9.0]` | 22.0× |
| `9095fe94` | Warm `page1` (142 KB JSON; 4.6 ms deflate) | 47.0 ms `[37.6..65.7]` | 5.8–6.5 ms `[5.5..27.2]` | 7.2–8.1× |
| `638754f8` (real, 22.75 MB, 187 mapper deltas) | Warm `cold_open` / `ff_cold` | 29.0 / 40.8 ms | 7.5 / 11.0 ms | 3.9× / 3.7× |

**Desktop (`--release`, `--garden 10000`, `n=3`, 0 errors):**

| Bundle | Metric | Before | After |
| --- | --- | ---: | ---: |
| `synth-long-5000` (781 rows) | `ff_ms` / `seq_ms` / `reop_ms` / `scr20` | 16.0 / 34.5 / 25.6 / 90.0 ms | 14.3 / 26.3 / 18.1 / 67.9 ms |
| `synth-xl-15000` (2,251 rows) | `all_ms` / `pres_ms` | 22.9 / 4.9 ms | 21.6 / 4.8 ms |

**Mobile (`process.cpuUsage()` paired microbench, `n=5`, plus `ChatScreen` on `synth-xl-15000`, 0 errors):**

| Workload | Before | After | Speedup |
| --- | ---: | ---: | ---: |
| Mermaid scan (30 mermaid rows) | 242.74 ms CPU | 1.55 ms CPU `[0.46..3.91]` | 156.6× |
| Mermaid scan (750 rows mentioning `"mermaid"`) | 5,139.11 ms CPU | 1.47 ms CPU `[1.27..2.07]` | 3,496× |
| `mentionsShown` (500 mentions × 10k seeds) | 77.56 ms CPU | 0.92 ms CPU `[0.49..2.08]` | 84.3× |
| `ChatScreen` full 3,001-row mount (`scr_all`, `n=3`) | 95.4 ms (68.9 ms above 4-row baseline) | 41.9 ms (~0–3 ms above baseline) | >20× in `ChatScreen` |
