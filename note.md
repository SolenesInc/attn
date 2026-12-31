# Align durable chat docs, guides, and feature map with the code

Brings the internal harness contract, user guides (`sessions.md`, `phone-app.md`), `drive-attn` feature map, and `.tsp` wire failure comments into line with the durable chat plot (`s-2rgk7z`, seed `s-wfdzpc`):

- **`docs/internal/harness-contract.md`**: documents the generic failure-wording rule, independent `Session.failure` and `pick_failure` ownership/clearing, failed `/compact` (`FailureKind::has_own_fix`), unread draft return vs. failed go-back `notice.withdrawn` on `stay/<id>`, `chat_continue` after a failed start, and `rust/attn-chats/src/chat/deadlines.rs`.
- **`docs/guide/reference/sessions.md` & `docs/guide/reference/phone-app.md`**: documents returned unread messages, failure cards, out-of-view and press/pick failure bars, independent failed-run vs. failed-pick clearing, **Stopping** / **Continue**, phone agent logos, and what needs an updated attn on the computer (with the `### Failures and stops` heading added to `rust/attn-asks/testdata/values.json`'s guide index snapshot).
- **`.agents/skills/drive-attn/features/`**: adds `chat-failures.md` and `chat-failures.drive` (moved and updated from `harnesses.drive` for current stop and failed-start behavior), updates `README.md`, `harnesses.md`, `agent-state.md`, and `phones.drive` (`"Something went wrong"`), and leaves `phones.md` untouched (13,999 B against the 14,000 B card limit).
- **`internal/protocol/schema/{main,home_gateway}.tsp`**: comment-only clarification of who reads `text` and `steps` on the wire (verified unchanged generated types via `make check-types`).

## Verification

- `./scripts/check-agent-docs`: PASS
- `bash -n .agents/skills/drive-attn/features/{chat-failures,harnesses,phones}.drive`: PASS
- `make check-types`: PASS (`diff ok`, comment-only `.tsp` changes)
- Live `drive chat-failures` on fresh non-production instance `docs-land-chk` (`attn preflight: PASS`, 0 failed, 0 warnings, rebased onto `df74ec4c66`): **3/3 PASS** (`1539 ms`, `1366 ms`, `2676 ms`), instance cleaned up.

## Review

Reviewed by Reviewer delegate (`s-vj1syz`, `durable-chat-docs-review.md`). Initial review on `8cf6998dee` reported 1 P0 (`chat-failures.drive` stale checks), 5 P1 findings, and 6 cuts; all were fixed and re-verified on `57f09d69ca` (approved to land after independent 3/3 live `drive chat-failures` pass). Rebased onto `df74ec4c66` (`4392520481`) with an identical range-diff (`=`).
