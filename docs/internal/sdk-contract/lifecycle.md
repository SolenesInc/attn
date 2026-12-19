# Lifecycle

How the SDK at the pin (0.3.353, CLI 2.1.353) starts, refuses and ends a CLI process, and how it reads the CLI's stdout. Each statement cites the scenario that shows it, or the probe on seed s-wsxfg8. Every `lifecycle` scenario except `close-mid-turn` and `return-mid-turn` runs the scripted CLI. A `timing` scenario's lifecycle times compare within the window below: the spread of 20 reference runs, doubled, from the fastest run minus half the spread to the slowest plus half.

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

| Delay | Scenario | 20 runs | Spread | Window |
| --- | --- | --- | --- | --- |
| stdin end to SIGTERM | `lifecycle/close-stubborn-cli` | 2,001.3 to 2,013.4 ms | 12.2 ms | 1,995.2 to 2,019.5 ms |
| SIGTERM to death | `lifecycle/close-stubborn-cli` | 4,999.9 to 5,011.7 ms | 11.8 ms | 4,994.0 to 5,017.7 ms |
| stdin end to SIGTERM | `lifecycle/close-cli-dies-on-sigterm` | 2,001.1 to 2,002.4 ms | 1.3 ms | 2,000.4 to 2,003.1 ms |
| SIGTERM to exit | `lifecycle/close-cli-dies-on-sigterm` | 0.06 to 0.12 ms | 0.06 ms | 0.03 to 0.14 ms |
| stdin end to the first SIGTERM | `lifecycle/abort-stubborn-cli` | 2,000.8 to 2,002.2 ms | 1.4 ms | 2,000.1 to 2,002.9 ms |
| the first SIGTERM to death | `lifecycle/abort-stubborn-cli` | 5,001.1 to 5,006.6 ms | 5.5 ms | 4,998.3 to 5,009.3 ms |
| stdin end to SIGTERM | `lifecycle/return-stubborn-cli` | 2,001.1 to 2,016.3 ms | 15.1 ms | 1,993.6 to 2,023.8 ms |
| SIGTERM to death | `lifecycle/return-stubborn-cli` | 5,001.2 to 5,018.1 ms | 17.0 ms | 4,992.7 to 5,026.6 ms |
| `initialize` to stdin end | `lifecycle/close-at-start` | 0.7 to 10.3 ms | 9.6 ms | -4.1 to 15.1 ms |
| stdin end to SIGTERM | `lifecycle/close-at-start` | 1,994.8 to 2,008.5 ms | 13.6 ms | 1,988.0 to 2,015.3 ms |
| SIGTERM to death | `lifecycle/close-at-start` | 5,001.5 to 5,013.2 ms | 11.7 ms | 4,995.7 to 5,019.0 ms |
| `initialize` to stdin end | `lifecycle/abort-at-start` | 0.2 to 8.9 ms | 8.7 ms | -4.1 to 13.3 ms |
| stdin end to the first SIGTERM | `lifecycle/abort-at-start` | 1,995.7 to 2,007.3 ms | 11.6 ms | 1,989.9 to 2,013.1 ms |
| the first SIGTERM to death | `lifecycle/abort-at-start` | 5,004.0 to 5,014.2 ms | 10.2 ms | 4,998.9 to 5,019.3 ms |
| `initialize` to stdin end | `lifecycle/initialize-never-answers-startup` | 1,002.0 to 1,004.4 ms | 2.4 ms | 1,000.8 to 1,005.6 ms |
| stdin end to exit | `lifecycle/initialize-never-answers-startup` | 0.07 to 0.13 ms | 0.07 ms | 0.03 to 0.17 ms |

Receipt: `go run ./scripts/sdk-parity timings --runs 20 <scenario>` on ai-sandbox (Linux), 2026-12-19. The `close-stubborn-cli` and `abort-stubborn-cli` samples are on seed s-7amjzt; the others are on seed s-wsxfg8.

## Start fails on an exit, a timeout or a refusal

- `query()` writes the user line of a string prompt right behind `initialize`, without waiting for the answer. A CLI that exits with code 3 before answering fails the query with `errorClass` `process_exited_nonzero` and `exitCode` 3. (`lifecycle/exit-during-initialize`)
- `startup()` writes nothing but `initialize` before the answer. A CLI that exits with code 3 first rejects `startup()` with the same kind. (`lifecycle/exit-during-startup`)
- `startup()` with `initializeTimeoutMs: 1000` and no answer rejects with `errorClass` `initialize_timeout`, `startupHooksOpen` 0 and `startupMark` `none`, ends stdin about 1,000 ms after `initialize`, and writes no prompt. (`lifecycle/initialize-never-answers-startup`)
- `query()` has no `initialize` timeout. It writes the prompt and yields the CLI's messages while `initialize` is unanswered. `initializationResult()` stays pending until `close()`, then rejects with `transportError` `query_closed`. (`lifecycle/initialize-never-answers-query`)
- With `mcpServers` sent in `initialize` (the default delivery), the SDK writes no prompt until the answer arrives. An answer without `mcp_servers_applied: true` makes the SDK refuse the session: the query fails with a `TelemetrySafeError` and no prompt is written. (`lifecycle/mcp-servers-unconfirmed`)
- The refusal ends stdin and sends SIGTERM with no 2,000 ms grace. In 30 runs against a CLI that ignores both, SIGTERM came 0.06 to 1.4 ms after stdin end (once 0.17 ms before it), usually twice and once only once, and the CLI died 5,003 to 5,012 ms after the last SIGTERM. The order varies, so the recording uses a CLI that exits on its own. (probe `lifecycle/mcp-refusal-stubborn-cli`, which is `lifecycle/mcp-servers-unconfirmed` with that CLI)
- The SDK never compares `claude_code_version`, so it has no minimum CLI version. It accepts `0.0.1`, and the MCP refusal follows `mcp_servers_applied` alone: `0.0.1` with the field is accepted, `2.1.353` without it is refused. (`lifecycle/claude-code-version-unchecked`, `lifecycle/mcp-servers-confirmed-any-version`, `lifecycle/mcp-servers-unconfirmed`)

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