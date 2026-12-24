# Lifecycle

How the SDK at the pin starts, refuses and ends a CLI process, and how it reads the CLI's stdout. Each statement cites the scenario that shows it. Every `lifecycle` scenario except `close-mid-turn`, `return-mid-turn`, `startup-hook-time-uncounted` and the `spare-*` scenarios runs the scripted CLI. A `timing` scenario's lifecycle times compare within the window below: the spread of every reference run measured, doubled, from the fastest run minus half the spread to the slowest plus half. The runs come in batches taken at different hours and host loads, because a batch of 20 taken at another hour can land outside the first batch's window: `close-at-start`'s SIGTERM once came 41 ms past it.

## Close, abort and return end stdin, then signal after a grace

- `close()` ends stdin first. If the CLI still runs 2,000 ms later, the SDK sends SIGTERM. If it still runs 5,000 ms after that, the SDK kills it with SIGKILL. (`lifecycle/close-stubborn-cli`)
- A CLI that exits on SIGTERM gets no SIGKILL. (`lifecycle/close-cli-dies-on-sigterm`)
- Aborting the query's controller does the same, but sends SIGTERM twice, 0.07 to 2.9 ms apart. The port sends it once (the `double-sigterm` deviation). The query fails with an `AbortError` whose `errorClass` is `aborted`. (`lifecycle/abort-stubborn-cli`)
- Breaking out of the message loop ends the process the same way as `close()`, with no error. (`lifecycle/return-stubborn-cli`)
- `close()` or an abort right after `query()` returns still writes `initialize` first, then ends stdin and waits the same 2,000 ms grace. After `close()` the query ends with no error; after an abort it fails with an `AbortError`. (`lifecycle/close-at-start`, `lifecycle/abort-at-start`)
- An `abortController` that is already aborted starts no process. With a string prompt `query()` itself throws an `AbortError`; with a stream prompt `query()` returns and its first read fails with an `AbortError`. (`lifecycle/abort-before-query`, `lifecycle/abort-before-stream-query`)
- An input stream that throws ends stdin at once, and the query fails with an `AbortError` whose `errorClass` is `aborted`. (`lifecycle/input-stream-throws`)
- `close()` while a `canUseTool` callback is still running aborts the callback's signal, and the answer the callback returns afterwards is never written. The real CLI finishes its turn after stdin ends and exits 0. Nothing it writes after stdin ends is yielded. (`lifecycle/close-mid-turn`)
- A CLI that exits with code 1 while a `canUseTool` callback is still running aborts the callback's signal, and the query fails with `errorClass` `process_exited_nonzero` and `exitCode` 1. (`lifecycle/exit-with-pending-ask`)
- A call still waiting when the CLI exits rejects before the query ends: with the query's own error after a nonzero exit, and with `transportError` `query_closed` after a clean one. (`lifecycle/exit-with-open-call`, `lifecycle/exit-clean-with-open-call`)
- `close()` or a broken message loop rejects each waiting call at once with `transportError` `query_closed`, and an answer the CLI writes after it reaches no one. (`lifecycle/close-with-open-call`)
- An abort leaves a waiting call open until the CLI is gone. An answer that comes first resolves it; otherwise it rejects with the query's `AbortError`. (`lifecycle/abort-answers-open-call`, `lifecycle/abort-with-open-call`)
- A `can_use_tool` or `hook_callback` that the CLI writes after `close()` ended stdin calls no callback, and the query ends with no error. (`lifecycle/ask-after-close`)
- Breaking out of the loop right after a callback answers still writes that answer before stdin ends. The real CLI finishes its turn and exits 0, and nothing it writes after stdin ends is yielded. (`lifecycle/return-mid-turn`)
- A `close()` after the SDK already ended stdin, as it does at a string prompt's `result`, still waits the grace: SIGTERM comes 2,000 ms after stdin ended, and SIGKILL 5,000 ms after that. (`lifecycle/close-after-stdin-ended`)
- After `close()` or a broken message loop ended the query, `setModel()` rejects with `transportError` `query_closed` and writes nothing to stdin, while `initializationResult()` still resolves with the CLI's `initialize` answer. (`lifecycle/call-after-end`)
- A call that needs the CLI's answer, made after `close()` and before the CLI is gone, rejects at once with the same `query_closed`: `initializationResult()` too when `initialize` was never answered. (`lifecycle/call-after-close`) Receipt: `calls.jsonl` written 7,010 to 7,024 ms before the end of a CLI that ignores stdin's end and SIGTERM, 12 reference runs, SDK 0.3.356, ai-sandbox, 2026-12-23.

| Delay | Scenario | Runs | Measured | Spread | Window |
| --- | --- | --- | --- | --- | --- |
| stdin end to SIGTERM | `lifecycle/close-stubborn-cli` | 60 in 3 batches | 2,001.3 to 2,013.4 ms | 12.2 ms | 1,995.2 to 2,019.5 ms |
| SIGTERM to death | `lifecycle/close-stubborn-cli` | 60 in 3 batches | 4,999.9 to 5,032.6 ms | 32.7 ms | 4,983.6 to 5,049.0 ms |
| stdin end to SIGTERM | `lifecycle/close-cli-dies-on-sigterm` | 80 in 4 batches | 2,001.1 to 2,020.0 ms | 18.9 ms | 1,991.6 to 2,029.4 ms |
| SIGTERM to exit | `lifecycle/close-cli-dies-on-sigterm` | 80 in 4 batches | 0.05 to 2.63 ms | 2.58 ms | -1.23 to 3.92 ms |
| stdin end to the first SIGTERM | `lifecycle/abort-stubborn-cli` | 60 in 3 batches | 2,000.8 to 2,010.5 ms | 9.76 ms | 1,995.9 to 2,015.4 ms |
| the first SIGTERM to death | `lifecycle/abort-stubborn-cli` | 60 in 3 batches | 5,001.1 to 5,031.8 ms | 30.7 ms | 4,985.7 to 5,047.1 ms |
| stdin end to SIGTERM | `lifecycle/return-stubborn-cli` | 60 in 3 batches | 2,001.1 to 2,021.0 ms | 19.9 ms | 1,991.2 to 2,031.0 ms |
| SIGTERM to death | `lifecycle/return-stubborn-cli` | 60 in 3 batches | 5,001.2 to 5,029.2 ms | 28.0 ms | 4,987.2 to 5,043.2 ms |
| `initialize` to stdin end | `lifecycle/close-at-start` | 80 in 4 batches | 0.19 to 10.3 ms | 10.1 ms | -4.87 to 15.4 ms |
| stdin end to SIGTERM | `lifecycle/close-at-start` | 80 in 4 batches | 1,994.8 to 2,056.7 ms | 61.9 ms | 1,963.9 to 2,087.7 ms |
| SIGTERM to death | `lifecycle/close-at-start` | 80 in 4 batches | 5,001.5 to 5,036.9 ms | 35.4 ms | 4,983.8 to 5,054.6 ms |
| `initialize` to stdin end | `lifecycle/abort-at-start` | 80 in 4 batches | 0.21 to 8.91 ms | 8.70 ms | -4.14 to 13.3 ms |
| stdin end to the first SIGTERM | `lifecycle/abort-at-start` | 80 in 4 batches | 1,995.3 to 2,011.8 ms | 16.5 ms | 1,987.1 to 2,020.1 ms |
| the first SIGTERM to death | `lifecycle/abort-at-start` | 80 in 4 batches | 5,004.0 to 5,043.0 ms | 39.0 ms | 4,984.5 to 5,062.5 ms |
| `result` to stdin end | `lifecycle/close-after-stdin-ended` | 60 in 3 batches | 2.53 to 24.0 ms | 21.5 ms | -8.20 to 34.7 ms |
| stdin end to SIGTERM | `lifecycle/close-after-stdin-ended` | 60 in 3 batches | 1,995.2 to 2,007.7 ms | 12.5 ms | 1,989.0 to 2,014.0 ms |
| SIGTERM to death | `lifecycle/close-after-stdin-ended` | 60 in 3 batches | 4,999.7 to 5,017.3 ms | 17.6 ms | 4,990.8 to 5,026.1 ms |
| `initialize` to stdin end | `lifecycle/initialize-never-answers-startup` | 80 in 4 batches | 995.2 to 1,009.6 ms | 14.4 ms | 988.0 to 1,016.8 ms |
| stdin end to exit | `lifecycle/initialize-never-answers-startup` | 80 in 4 batches | 0.06 to 0.33 ms | 0.27 ms | -0.07 to 0.46 ms |
| the `initialize` answer to stdin end | `lifecycle/mcp-servers-unconfirmed-stubborn-cli` | 60 in 3 batches | 2.16 to 4.24 ms | 2.08 ms | 1.12 to 5.28 ms |
| stdin end to the first SIGTERM | `lifecycle/mcp-servers-unconfirmed-stubborn-cli` | 60 in 3 batches | 0.49 to 0.83 ms | 0.34 ms | 0.32 to 1.01 ms |
| the first SIGTERM to death | `lifecycle/mcp-servers-unconfirmed-stubborn-cli` | 60 in 3 batches | 5,002.1 to 5,007.3 ms | 5.16 ms | 4,999.5 to 5,009.8 ms |

Receipt: `go run ./scripts/sdk-parity timings --runs 20 <scenario>` on ai-sandbox (Linux, 22 cores), 2026-12-19, batches of 20 taken from 02:02 to 05:03 at load averages between 6 and 26: each scenario alone, all seven in parallel twice, and four of them one after another. The first `close-stubborn-cli` and `abort-stubborn-cli` batches are on seed s-7amjzt; the others are on seed s-wsxfg8. The `close-after-stdin-ended` batches were taken from 08:06 to 08:14 at load averages between 15 and 28, two alone and one beside other recordings, and are on seed s-5b7xc8. The `mcp-servers-unconfirmed-stubborn-cli` batches were taken on 2026-12-19, from 09:20 to 09:25 at load averages between 1.3 and 2, and are on seed s-5b7xc8.

## Start fails on an exit, a timeout or a refusal

- `query()` writes the user line of a string prompt right behind `initialize`, without waiting for the answer. A CLI that exits with code 3 before answering fails the query with `errorClass` `process_exited_nonzero` and `exitCode` 3. (`lifecycle/exit-during-initialize`)
- `startup()` writes nothing but `initialize` before the answer. A CLI that exits with code 3 first rejects `startup()` with the same kind. (`lifecycle/exit-during-startup`)
- `startup()` with `initializeTimeoutMs: 1000` and no answer rejects with `errorClass` `initialize_timeout`, `startupHooksOpen` 0 and `startupMark` `none`, ends stdin about 1,000 ms after `initialize`, and writes no prompt. (`lifecycle/initialize-never-answers-startup`)
- `query()` has no `initialize` timeout. It writes the prompt and yields the CLI's messages while `initialize` is unanswered. `initializationResult()` stays pending until `close()`, then rejects with `transportError` `query_closed`. (`lifecycle/initialize-never-answers-query`)
- `initializationResult()` settles at the `initialize` answer, before a `setModel()` that the CLI answers later. When the CLI refuses `initialize`, it rejects with `errorClass` `control_request_failed`, and the query runs on: the open `setModel()` waits, here until the exit rejects it. (`lifecycle/initialization-result-beside-open-call`, `lifecycle/initialization-result-refused-beside-open-call`)
- With `mcpServers` sent in `initialize` (the default delivery), the SDK writes no prompt until the answer arrives. An answer without `mcp_servers_applied: true` makes the SDK refuse the session: the query fails with a `TelemetrySafeError` and no prompt is written. (`lifecycle/mcp-servers-unconfirmed`)
- The SDK never compares `claude_code_version`, so a version alone never makes it refuse a CLI. It accepts `0.0.1`, and the MCP refusal follows `mcp_servers_applied` alone: `0.0.1` with the field is accepted, `2.1.353` without it is refused. (`lifecycle/claude-code-version-unchecked`, `lifecycle/mcp-servers-confirmed-any-version`, `lifecycle/mcp-servers-unconfirmed`)
- After that refusal the SDK ends stdin and sends SIGTERM at once, with no grace, twice, 0.1 to 0.6 ms apart. A CLI that ignores both is killed with SIGKILL 5,000 ms after the first (changelog 0.3.349#11). (`lifecycle/mcp-servers-unconfirmed-stubborn-cli`)
- Under `startup()` the same refusal rejects `startup()` with a `TelemetrySafeError`, and no prompt is written. (`lifecycle/startup-mcp-servers-unconfirmed`)
- `startup()` whose CLI answers `initialize` with an `error` rejects with `errorClass` `control_request_failed`, writes no prompt, and stops the CLI as `close()` does. (`lifecycle/startup-initialize-error`, `lifecycle/startup-initialize-error-stubborn-cli`)
- When `initializeTimeoutMs` expires while the CLI reports a `SessionStart` hook running (a `system/hook_started` with no `hook_response` yet) after a `keep_alive` carrying `startup_mark` `before_loadInitialMessages`, `startup()` rejects with `initialize_timeout`, `startupHooksOpen` 1, that `startupMark` and `startupMarkAgeMs`, the time since that mark. (`lifecycle/startup-hook-open-at-expiry`)
- Only `SessionStart` and `Setup` hooks count in `startupHooksOpen`, each `hook_id` once. The other hook events the SDK declares do not. (`lifecycle/startup-hooks-open-by-event`)
- Without `initializeTimeoutMs`, the 60,000 ms default does not count the time the CLI reports one of those hooks running. A project `SessionStart` hook that sleeps 65 s holds the real CLI's `initialize` answer for 65 s, between `system/hook_started` and `system/hook_response`, and `startup()` still resolves; the prompt follows the answer and the turn runs. (`lifecycle/startup-hook-time-uncounted`)

Receipt for `pin.json` `floor` 2.1.349, the oldest CLI attn drives: `sdk-parity floor --probe` with SDK 0.3.353 on 202b02a1e9's corpus, fake API behind each CLI and egress refused, 2026-12-20. On each CLI from 2.1.352 down to 2.1.349 the port matches the reference in the 188 scenarios then in force that use the real CLI, and the reference shows no error answer or silence its recording lacks in any of the 211 recordings of the real CLI. On eaf7cf92d5, `live` matches all 407 scenarios in force on CLIs 2.1.350 and 2.1.349. On CLI 2.1.348 the reference does not end `interrupt/during-tool` or `attn-chat/interrupt-during-tool` within its tripwire, in five probes over 15 hours. The probe tables are on seed s-71wbt5.

## A prewarmed spare parks until one claim binds it

- `prewarm()` spawns the CLI with `--await-claim` after every other flag and the environment `startup()` gives it, `CLAUDE_CODE_SDK_READS_STARTUP_MARKS=1` included, in a new folder `spare-<6 letters or digits>` under `$CLAUDE_CONFIG_DIR/spares`. It writes `initialize` with the prewarm options' `systemPrompt`, `[""]` without one, and resolves on the answer. The CLI writes `system/ui_invalidate` before that answer, and the SDK yields it once the spare is claimed. (`lifecycle/spare-claim-cwd`, `lifecycle/spare-model-call`)
- `claim()` writes `claim_session` with the claim's `cwd`, `include_initialize: true` and `sdk_mcp_servers: []`, then the prompt, without waiting for the answer. Claim options go into `claim_session` as `append_system_prompt`, `permission_mode`, `env`, `additional_directories` (relative entries as given), `title` and `agents`. (`lifecycle/spare-claim-append-system-prompt`, `spare-claim-permission-mode`, `spare-claim-env-oauth-token`, `spare-claim-additional-directories`, `spare-claim-title`, `spare-claim-agents`)
- `model` and `maxThinkingTokens` stay out of `claim_session`: the SDK writes `set_model` or `set_max_thinking_tokens` right behind it, before the prompt. (`lifecycle/spare-claim-model`, `spare-claim-max-thinking-tokens`)
- A `settings` overlay goes ahead of `claim_session` as `apply_flag_settings`, and the SDK writes the prompt only once both are answered. `effortLevel: "high"` reaches the model request as `output_config.effort`. (`lifecycle/spare-claim-settings`)
- The CLI answers `claim_session` with `cwd`, `initialize`, `parked_ms`, `sdk_mcp_settled`, `session_id` and `status`, and `claimed` resolves with `cwd`, `sessionId`, `parkedMs` and `sdkMcpSettled`. The session's `system/init` carries the claim's folder, model, permission mode, agents and `additional_directories` resolved against the folder. A `title` adds `system/session_title_changed` and a `permissionMode` adds `system/status`, both before the answer. In the model request, `appendSystemPrompt` follows the prewarm `systemPrompt` in one system block, after a blank line. (`lifecycle/spare-claim-cwd`, `spare-claim-model`, `spare-claim-permission-mode`, `spare-claim-agents`, `spare-claim-additional-directories`, `spare-claim-title`, `spare-claim-append-system-prompt`, `spare-model-call`)
- `CLAUDE_CODE_OAUTH_TOKEN`, `CLAUDE_CODE_SESSION_ACCESS_TOKEN` and `CLAUDE_CODE_HOST_SESSION_ID` in the claim's `env` are accepted. With `ANTHROPIC_API_KEY` in the spare's environment, the request after an OAuth token still carries `x-api-key`. (`lifecycle/spare-claim-env-oauth-token`, `spare-claim-env-session-access-token`, `spare-claim-env-host-session-id`)
- A claim the CLI refuses gets an error answer to `claim_session`: `env_key_not_claimable: …` for any other `env` key, `cwd_not_found: …` for a missing folder, and `permission_mode_not_claimable: …` for `permissionMode: "bypassPermissions"` on a spare not launched with `--dangerously-skip-permissions`. The CLI then answers the prompt the SDK already sent with an `error_during_execution` result and exits 1 once stdin ends. `claimed` rejects with `errorClass` `control_request_failed` and the code its message starts with, and the query fails with `errorClass` `error_result`. (`lifecycle/spare-claim-env-refused`, `spare-claim-cwd-missing`, `spare-claim-permission-mode-refused`)
- At a refused `claim_session` the SDK rejects `claimed` at once, whatever else the CLI has not answered, and ends stdin. A prompt held behind a `settings` overlay is never written. (`lifecycle/spare-claim-settings-env-refused`)
- A refused `settings` overlay rejects `claimed` with `settings_not_applied` once the CLI answered the claim's other requests, also when it refused the model too. The error is a `TelemetrySafeError` whose `claim` holds what `claimed` would have resolved with. The SDK then ends the query as `close()` does: the prompt is never written, and a nonzero exit is no error. When `claim_session` is refused too, `claimed` gives that refusal. (`lifecycle/spare-claim-settings-refused`, `spare-claim-settings-and-session-refused`)
- A refused `set_model` or `set_max_thinking_tokens` rejects `claimed` with `option_not_applied` and the same `claim`, and the session runs on. (`lifecycle/spare-claim-model-refused`)
- An unknown `model` is not refused: `set_model` answers with the id as given, the model request carries it, and the CLI writes `[claude-code:unrecognized_model]` to stderr. (`lifecycle/spare-claim-model-unknown`)
- A hook key in `settings`, such as `disableAllHooks`, makes `claim()` throw a `TelemetrySafeError` and write nothing, and the spare stays parked until `close()`. (`lifecycle/spare-claim-settings-hooks`)
- `close()` before a claim stops the CLI as a query's `close()` does, and a CLI that heeds the end of stdin exits 0. `claimed` rejects with `spare_closed` and `exited` settles. (`lifecycle/spare-close-unclaimed`, `lifecycle/spare-close-unclaimed-stubborn-cli`)
- A spare whose CLI dies before a claim, killed by SIGKILL or exiting 143 on SIGTERM, rejects `claimed` with `spare_exited` and settles `exited`. A later `claim()` throws and writes nothing. (`lifecycle/spare-killed-before-claim`, `spare-terminated-before-claim`)
- A claim the CLI has not answered when it exits rejects `claimed` with the query's own error, and after a clean exit with `transportError` `query_closed`. An abort does the same with its `AbortError`, once the CLI is gone. `close()` rejects it at once with `query_closed`, and a late answer to the claim reaches no one. An overlay refused before the end does not change that. Once the CLI accepted `claim_session`, an option it has not answered when the query ends counts as refused. (`lifecycle/spare-claim-open-at-exit`, `spare-claim-open-at-clean-exit`, `spare-claim-open-at-abort`, `spare-claim-open-at-close`, `spare-claim-settings-refused-at-exit`, `spare-claim-model-open-at-exit`)
- A second `claim()` throws and writes nothing, and the first claim's session runs on. (`lifecycle/spare-second-claim`)
- After each of these runs, the spare's folder is gone, a killed spare's too. Receipt: 0 entries left in `spares` in each of 560 run roots, 2026-12-20, on seed s-5b7xc8.

## Stdout is read line by line as JSON.parse reads it

- A line that is not JSON, an empty line, a line of spaces and a cut-off object are skipped. A JSON array and an object with no `type` are yielded as they are. (`lifecycle/malformed-lines`)
- A line holding a JSON number fails the query with a `TypeError`, and the SDK stops the CLI as `close()` does. (`lifecycle/scalar-line`, `lifecycle/scalar-line-stubborn-cli`) At that line each call still waiting rejects with the same `TypeError`, even when the CLI answers it right after, and an open callback's signal aborts. A call made once the query failed rejects with `transportError` `query_closed`. (`lifecycle/scalar-line-open-call-and-ask`) A prewarmed spare whose CLI writes it rejects `claimed` with that `TypeError` once a claim began, and with `spare_exited` before one. (`lifecycle/spare-scalar-line-during-claim`, `lifecycle/spare-scalar-line-before-claim`)
- The SDK holds the error that ends such a query, or one it refused, until the CLI exits or 2 s passed, whichever is first. The port gives it at once. No channel compares when an error comes. Receipt: `errors.jsonl` written 2,007 to 2,045 ms after the CLI started with a CLI that ignores the end of stdin, and 1,036 to 1,047 ms with one that exits 1,000 ms after it, SDK 0.3.356, ai-sandbox, 2026-12-23.
- A final line with no newline after it is never yielded. (`lifecycle/unterminated-final-line`)
- A 262,505-byte line, a text block of 262,144 characters, is yielded whole, the same text as its stdout line. (`lifecycle/long-line`)
- An integer above 2^53 is read as the nearest double: `9007199254740993` is yielded as `9007199254740992`. (`lifecycle/integer-above-2-53`)
- Of two equal keys in one object, the last wins. (`lifecycle/duplicate-keys`)
- Invalid UTF-8 becomes U+FFFD as the WHATWG decoder decodes it: one U+FFFD for each maximal invalid subsequence, where Go's decoder writes one for each byte. (`lifecycle/invalid-utf8`)

| Bytes in the line | Yielded |
| --- | --- |
| `80` | one U+FFFD |
| `E2 82` then `c` | one U+FFFD, then `c` |
| `FF` | one U+FFFD |
| `C0 AF` | two U+FFFD |
| `ED A0 80` | three U+FFFD |
| `F0 9F 98` then `g` | one U+FFFD, then `g` |

## Control traffic is matched by request id

- A call made right after `query()`, `query()` on a `startup()` process or `claim()` without `settings` is written behind the string prompt. (`lifecycle/call-right-after-prompt`, `lifecycle/startup-call-right-after-prompt`, `lifecycle/spare-call-right-after-claim`)
- A `control_cancel_request` for a pending `can_use_tool` aborts the callback's signal. The SDK still writes the answer the callback returns. (`lifecycle/cancel-pending-ask`)
- A CLI request whose `request_id` matches one still waiting for its answer is ignored: no callback runs and nothing is written. The same id after its answer is a new request. (`lifecycle/duplicate-request-id`)
- A `control_response` whose id matches no pending request, a success or an error, is dropped with no message and no error. A later `setModel()` resolves with its own answer. (`lifecycle/unmatched-control-responses`)
