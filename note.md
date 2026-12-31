## Return released in-doubt steers after a failed run

Fixes bug `93083dc` (seed `s-h3m5qg`, plot `s-2rgk7z`).

When a run failed while background work kept an `attnx` or Claude (`streamjson`) agent alive, a person's steer held in doubt stayed `InputState::STORED`. Previously `writer.rs` only ran `return_waiting_on_failure` on the failure commit itself and mappers only populated `batch.holding` while background tasks were active. If the agent later released the steer (`attnx` `submission` `unanswered`/`entry: 0`, Claude `command_lifecycle` `cancelled`, or process exit), the message stayed `STORED` and went out unasked ahead of the next message; if background work ended first while the steer was still in doubt, it could be dropped early or cause `reconcile` to stop the agent on restart.

Flow of a held person steer after a failed run:

```mermaid
sequenceDiagram
    participant Person
    participant Writer as chatlog writer/due
    participant Mapper as attnx / streamjson
    participant Agent

    Person->>Writer: steer (seq=2, comes_back=true)
    Mapper->>Agent: submit steer
    Agent-->>Mapper: run failed (background active)
    Mapper->>Writer: commit(End failed, holding=Some([input-2]))
    Note over Writer: failed_after_input=2, input-2 stays STORED
    alt Agent drops steer or exits (before or after new message)
        Agent-->>Mapper: unanswered / cancelled / exit
        Mapper->>Writer: commit(holding=Some([]) or journal_ended)
        Writer-->>Person: input-2 -> UNSENT, returned to draft once
        Note over Writer: due() excludes pre-failure person inputs; new message goes alone
    else Agent takes steer (even after background ends first)
        Agent-->>Mapper: placed+user / started
        Mapper->>Writer: commit(Move(SENT), holding=Some([]))
        Note over Writer: recorded once, never returned, failed_after_input=0
    end
```

### Changes

- **`Batch.holding: Option<Vec<String>>`** (`rust/attn-harness/src/chatlog.rs`, `rust/attn-chats/src/chat/conn.rs`): live mapper steps default `holding` to `Some(Vec::new())`, closed journals treat it as `Some(Vec::new())`, and non-step commits leave it `None` so approvals, picks, `WordsBack`, and `/compact` never disturb held steers.
- **Single writer rule + `due()` guard** (`rust/attn-harness/src/chatlog/session/{mod,reads,writer,tree}.rs`): `writer.rs` returns unheld pre-failure person inputs (`comes_back && seq <= failed_after_input`) on any commit that fails a run, speaks for the agent (`holding.is_some()`), or closes the journal, then resets `failed_after_input = 0` once `!waits_after_failure` and no pre-failure person steer stays `STORED`. `reads.rs` `due()` excludes pre-failure person steers even after a new message clears `waits_after_failure`; `TakeFirst` preserves their `seq`, and `tree.rs:open` resets `failed_after_input = 0`.
- **Truthful mapper holds & clean exit** (`rust/attn-chats/src/attnx/stream.rs`, `rust/attn-chats/src/streamjson/mapper.rs`, `rust/attn-chats/src/chat/pump.rs`, `rust/attn-chats/src/chat.rs`): both mappers call `hold_inputs(steering_inputs())` whenever `turn.can_open(st)`, matching the line-reading gate even after background work finishes. `attnx/stream.rs:exited` clears pending steers and arms `stop_on_open` whenever `!turn.open`, and avoids restarting on interrupted background work while waiting after a failure. `pump.rs` checks `log().stored()` when `opts.unanswered` is non-empty so `reconcile` does not stop a live agent holding a steer across a restart. `Conn::close_journal` and `Chat::follow` call `return_unread` when closing a dead journal.
- **ACP**: unaffected — `steers_by_prompt` moves inputs to `SENT` immediately, and `caps.steering` never calls `hold_inputs` and unconditionally stops the agent on failed `end_run`.

### Verification & review

- All four reported cases (`attnx` unanswered, `attnx` exit, Claude cancelled, Claude exit) reproduced on base `5cd0884a8a` (`left: [], right: ["in doubt steer"]`).
- 18 new plays in `rust/attn-chats/tests/play/in_doubt_steers.rs` (4 cases + 4 restart variants + 2 background-ends-first + 2 restart variants + 2 non-person bot-steer + 4 new-message-before-decision plays), all 28 existing `in_doubt_steers.rs` plays, `branch::as_recorded`, and 2 `chat_tasks` tests pass on `taskset -c 0-3`.
- `make lint-harness`, `cargo fmt --check`, and `cargo clippy --locked -p attn-harness -p attn-chats --tests -- -D warnings` pass.
- Reviewed by Reviewer delegate (`s-xcg0dk`, Gemini Neon `xhigh`; 0 P0 / 0 P1 findings after aligning `hold_inputs` with `turn.can_open(st)`) and Orchestrator (`Chat error handling`, Claude Opus; Q1–Q7 answered and verified), plus fresh `verify-harness` reader (`d6e7eba4`).
