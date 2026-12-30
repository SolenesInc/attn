# Press-failure bar above the message box and Stopping state (s-jaqg4d, Change 4)

## What changed

- **Press-failure bar above the message box (Table A + A9 + chat-tile refusals):** Refused chat actions (`stop`, `continue`, `model`, `mode`, `go_back`, `compact` / typed `/compact`, `send`, `approve`, `attach`, `dismiss`, chat rule revoke, bare `/effort`, `place::cannot_send`, stash full/picture error, bot empty-state `open_page`) now show a dismissible per-chat bar (`tile.<pane>.chat.refused`) directly above the composer with settled sentences, collapsible `Details` / `Hide details`, and `×` (`Dismiss`), stacking below any standing failure bar (D1). Words, pictures, chips, and buttons remain intact; the bar clears on `×`, `Esc` (before leaving an away branch or closing a standing failure card), disconnect/reconnect in both main and popped-out windows (D4), or the next action in that chat. Refused sends that already open setup or a limit warning bar clear `talk.refused` so only one surface appears for one cause.
- **Stopping state:** Exposes optional `stoppingSince?: safeint` on `ChatState` derived in `rust/attn-harness/src/timeline/source.rs` from the open run's first `stop/` notice (`seq > min(working.run_entry, compacting.seq)`), surviving daemon restarts and steering while stopping without leaking post-`End` stops onto later runs. Desktop renders muted `"Stopping for Ns"` in `t.text_secondary` with a disabled turning ring (`Stopping`), hides open-run, failed/cut_short, and duplicate `stop/` notices (preserving `_tag: "turn"` boundaries via `Chat::shown_raw()`), and shows `"interrupted"` once when the agent stops.
- **Failed `/compact` under standing `context_full`:** While `"This chat is too long for the model"` stands, subsequent `compaction_failed` dividers render as bare `"Compaction failed"` and the card's (and sticky bar's) `Details` holds the latest compaction failure reason; without a standing `context_full` card, the divider keeps its inline reason.

```mermaid
flowchart LR
  Press["Refused chat press / send"] --> Bar["Press-failure bar above composer\n(sentence · Details · ×)"]
  Standing["Standing failure bar (scrolled)"] --> Dock["Composer dock"]
  Bar --> Dock
  Stop["Press Stop while working"] --> Source["timeline/source.rs\nstoppingSince from open run's first stop/"]
  Source --> UI["Muted 'Stopping for Ns' + disabled turning ring\n(hide open-run & failed stop/ rows)"]
  UI -->|"Agent stops (End)"| Done["Idle · 'interrupted' shown once · at rest"]
```

## Live real-app screenshots (C38)

![Stopping state (dark)](https://land-feed.caketroll.cloud/m/SolenesInc/attn/24eb816e40088206224a69201da5650b3d958ad823d1530468d82400e97ce597.png)
![Press-failure bar closed (dark)](https://land-feed.caketroll.cloud/m/SolenesInc/attn/da073b15c4cbf17ffbcf8296059fd7785e16e7eea96e14d545a498633e8aff29.png)
![Press-failure bar with Details open (dark)](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6f1518380bed8cd2b61dbdf931c441d6dfccff899027e0b4ddf4401de20bf232.png)
![Failed Compact with bare divider and Details open on standing card (dark)](https://land-feed.caketroll.cloud/m/SolenesInc/attn/5f72cf5a05161c74110de71c4f6f7eb604109ef12917a4117845a35f318c4076.png)
![D1 stacked bars with Details open (dark)](https://land-feed.caketroll.cloud/m/SolenesInc/attn/450aacd971748938fd0e1f23dd4e0d94b02613df59f892ede1c56648caa25d7b.png)
![D1 stacked bars with Details open (light)](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d1d670056bad4beb9797fbcb8f373f54060a50781b730dc4655876779ad75408.png)

## Verification

- **Native desktop wire tests:** 43/43 named tests passed (1.65s), including `runtime_is_at_rest()`, popped-out window disconnect, `_tag: "turn"` boundary, rule revoke + setup deduplication, and bare `Compaction failed` / standing `Details`.
- **Rust daemon & harness:** `the_harness_packages_answer_as_go_does` passed (untouched golden); 36/36 named `attn-chats --test plays` passed (13.95s, including `attnx_339` untouched golden, multi-protocol Stopping across `claude`/`acp`/`attnx`, steer while stopping, two stops, stop after end, idle compact withdrawal, peer interrupt, and stopped compact flush).
- **Go daemon tests:** 25/25 named `internal/daemon` tests passed.
- **Lints & reviews:** `make check-types`, `make lint-harness`, `make check-native`, Rust `cargo fmt --check` + `cargo clippy -- -D warnings`, `verify-harness` (with fresh reader), `verify-tests`, `verify-perf`, and independent Reviewer sign-off (`May it land: Yes`).
