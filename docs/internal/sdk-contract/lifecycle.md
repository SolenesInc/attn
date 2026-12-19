# Lifecycle

How the SDK at the pin (0.3.353, CLI 2.1.353) starts, refuses and ends a CLI process, and how it reads the CLI's stdout. Each statement cites the scenario that shows it. Every `lifecycle` scenario except `close-mid-turn`, `return-mid-turn` and `startup-hook-time-uncounted` runs the scripted CLI. A `timing` scenario's lifecycle times compare within the window below: the spread of every reference run measured, doubled, from the fastest run minus half the spread to the slowest plus half. The runs come in batches taken at different hours and host loads, because a batch of 20 taken at another hour can land outside the first batch's window: `close-at-start`'s SIGTERM once came 41 ms past it.

## Close, abort and return end stdin, then signal after a grace

- `close()` ends stdin first. If the CLI still runs 2,000 ms later, the SDK sends SIGTERM. If it still runs 5,000 ms after that, the SDK kills it with SIGKILL. (`lifecycle/close-stubborn-cli`)
- A CLI that exits on SIGTERM gets no SIGKILL. (`lifecycle/close-cli-dies-on-sigterm`)
- Aborting the query's controller does the same, but sends SIGTERM twice, 0.07 to 2.9 ms apart. The port sends it once (the `double-sigterm` deviation). The query fails with an `AbortError` whose `errorClass` is `aborted`. (`lifecycle/abort-stubborn-cli`)
- Breaking out of the message loop ends the process the same way as `close()`, with no error. (`lifecycle/return-stubborn-cli`)
- `close()` or an abort right after `query()` returns still writes `initialize` first, then ends stdin and waits the same 2,000 ms grace. After `close()` the query ends with no error; after an abort it fails with an `AbortError`. (`lifecycle/close-at-start`, `lifecycle/abort-at-start`)
- An `abortController` that is already aborted starts no process. With a string prompt `query()` itself throws an `AbortError`; with a stream prompt `query()` returns and its first read fails with an `AbortError`. (`lifecycle/abort-before-query`, `lifecycle/abort-before-stream-query`)
- An input stream that throws ends stdin at once, and the query fails with an `AbortError` whose `errorClass` is `aborted`. (`lifecycle/input-stream-throws`)
- `close()` while a `canUseTool` callback is still running aborts the callback's signal, and the answer the callback returns afterwards is never written. The real CLI finishes its turn after stdin ends and exits 0. Nothing it writes after stdin ends is yielded. (`lifecycle/close-mid-turn`)
- Breaking out of the loop right after a callback answers still writes that answer before stdin ends. The real CLI finishes its turn and exits 0, and nothing it writes after stdin ends is yielded. (`lifecycle/return-mid-turn`)
- A `close()` after the SDK already ended stdin, as it does at a string prompt's `result`, still waits the grace: SIGTERM comes 2,000 ms after stdin ended, and SIGKILL 5,000 ms after that. (`lifecycle/close-after-stdin-ended`)
- After `close()` or a broken message loop ended the query, `setModel()` rejects with `transportError` `query_closed` and writes nothing to stdin, while `initializationResult()` still resolves with the CLI's `initialize` answer. (`lifecycle/call-after-end`)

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
- With `mcpServers` sent in `initialize` (the default delivery), the SDK writes no prompt until the answer arrives. An answer without `mcp_servers_applied: true` makes the SDK refuse the session: the query fails with a `TelemetrySafeError` and no prompt is written. (`lifecycle/mcp-servers-unconfirmed`)
- The SDK never compares `claude_code_version`, so a version alone never makes it refuse a CLI. It accepts `0.0.1`, and the MCP refusal follows `mcp_servers_applied` alone: `0.0.1` with the field is accepted, `2.1.353` without it is refused. (`lifecycle/claude-code-version-unchecked`, `lifecycle/mcp-servers-confirmed-any-version`, `lifecycle/mcp-servers-unconfirmed`)
- After that refusal the SDK ends stdin and sends SIGTERM at once, with no grace, twice, 0.1 to 0.6 ms apart. A CLI that ignores both is killed with SIGKILL 5,000 ms after the first (changelog 0.3.349#11). (`lifecycle/mcp-servers-unconfirmed-stubborn-cli`)
- `startup()` whose CLI answers `initialize` with an `error` rejects with `errorClass` `control_request_failed`, writes no prompt, and ends stdin with no signal. (`lifecycle/startup-initialize-error`)
- When `initializeTimeoutMs` expires while the CLI reports a `SessionStart` hook running (a `system/hook_started` with no `hook_response` yet) after a `keep_alive` carrying `startup_mark` `before_loadInitialMessages`, `startup()` rejects with `initialize_timeout`, `startupHooksOpen` 1, that `startupMark` and `startupMarkAgeMs`, the time since that mark. (`lifecycle/startup-hook-open-at-expiry`)
- Without `initializeTimeoutMs`, the 60,000 ms default does not count the time the CLI reports a `SessionStart` hook running. A project `SessionStart` hook that sleeps 65 s holds the real CLI's `initialize` answer for 65 s, between `system/hook_started` and `system/hook_response`, and `startup()` still resolves; the prompt follows the answer and the turn runs. (`lifecycle/startup-hook-time-uncounted`)

Receipt for `pin.json` `floor` 2.1.326, the lowest CLI the reference SDK runs with: SDK 0.3.353 against real CLIs 2.1.N, fake API behind them and egress refused, 2026-12-19. CLI 2.1.326 runs every corpus scenario that uses the real CLI with the errors its recording holds. CLI 2.1.325 sends no `mcp_servers_applied`, so the SDK refuses it in `mcp/stdio-tool-and-resource` and `mcp/http-tool-and-resource` with a `TelemetrySafeError`. Without `mcpServers` the SDK runs `turns/plain-turn` on CLI 2.1.250. The probe and its table are on seed s-wsxfg8.

## Stdout is read line by line as JSON.parse reads it

- A line that is not JSON, an empty line, a line of spaces and a cut-off object are skipped. A JSON array and an object with no `type` are yielded as they are. (`lifecycle/malformed-lines`)
- A line holding a JSON number ends the query with a `TypeError`, and the SDK then ends stdin. (`lifecycle/scalar-line`)
- A final line with no newline after it is never yielded. (`lifecycle/unterminated-final-line`)
- A 262,505-byte line, a text block of 262,144 characters, is yielded whole: the recording's yielded block carries the same scrub hash and length as its stdout line. (`lifecycle/long-line`)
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

- A `control_cancel_request` for a pending `can_use_tool` aborts the callback's signal. The SDK still writes the answer the callback returns. (`lifecycle/cancel-pending-ask`)
- A CLI request whose `request_id` matches one still waiting for its answer is ignored: no callback runs and nothing is written. The same id after its answer is a new request. (`lifecycle/duplicate-request-id`)
- A `control_response` whose id matches no pending request, a success or an error, is dropped with no message and no error. A later `setModel()` resolves with its own answer. (`lifecycle/unmatched-control-responses`)
