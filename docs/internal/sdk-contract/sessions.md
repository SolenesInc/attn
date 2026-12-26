# Sessions

How the SDK at the pin asks the CLI to resume, continue, fork, name and rewind a session, and what happens when the session is gone. It also answers the session requests a CLI sends it. Each statement cites the scenario, the probe or the sweep case (`corpus/sweep.jsonl`) that shows it. The sweep holds every `Options` value alone and beside each other field.

## Resume, continue and fork choose the history

- `resume` gives `--resume=<session id>`. The resumed session keeps its id, and its first request to the model holds the earlier turn. (scenario `sessions/resume-by-id`)
- `title` goes in initialize as `title`. On every start the CLI writes `system/session_title_changed` with the title it holds, and on a resume with a new title, a second one with the new title. (scenario `sessions/resume-by-id`)
- `continue: true` gives `--continue`, and the CLI continues the latest session in its working directory, with the same id and the earlier turn. (scenario `sessions/continue-latest`)
- `forkSession: true` beside `resume` gives `--resume=<id> --fork-session`. The fork gets a new session id and holds the earlier turn. With `sessionId` it gets that id, from `--session-id=<id>` after `--fork-session`. A later plain resume of the original holds only the original's own turn. (scenario `sessions/fork`)
- `sessionId` gives `--session-id=<id>`, the session takes that id, and `resume` with it finds the session. (scenario `sessions/session-id`)
- `resumeSessionAt` gives `--resume-session-at=<uuid>` after `--fork-session`. The fork keeps the message it names and all before it, and drops what follows. At the first prompt the model sees that prompt joined to the new one, without its reply. To leave a prompt out, name the last message before it. (scenario `sessions/resume-at-message`)
- `resumeDropsTurn` gives `--resume-drops-turn=<uuid>` last. Resuming at the second prompt or at the first, each dropping the second turn, ends with an `error_during_execution` result. `query()` throws `error_result`, and the CLI exits 1. (scenario `sessions/resume-at-message`)
- `sessionStore` gives `--session-mirror`. (sweep `sessionStore#0`)

## Some combinations reach the CLI and fail there

- A `sessionId` that is not a UUID is passed as given. The CLI exits 1, and `query()` throws `process_exited_nonzero` with `exitCode` 1. (scenario `sessions/refused-combinations`)
- `continue` with `resume` gives `--continue --resume=<id>`, and the CLI resumes that session. (scenario `sessions/refused-combinations`)
- `sessionId` with `resume` and no `forkSession` gives both flags. The CLI exits 1, and `query()` throws `process_exited_nonzero`. (scenario `sessions/refused-combinations`)

## A gone session ends with an error result

- `resumeSessionAt` naming a message the session does not hold ends with an `error_during_execution` result before `system/init`. `query()` throws `error_result`, and the CLI exits 1. (scenario `sessions/gone`)
- `persistSession: false` gives `--no-session-persistence`, and the CLI does not keep the session. `resume` naming it, or naming a session id that never existed, gets no `initialize` answer and no `system/init`: the CLI writes one `error_during_execution` result for that session id with `errors: ["No conversation found with session ID: <id>"]` and exits 1. The caller is yielded that result, then `query()` throws `error_result` with `startupFailureReason: resume_target_not_found`. (scenario `sessions/gone`)

## rewindFiles needs file checkpointing

- `rewindFiles(userMessageId, {dryRun: true})` sends `rewind_files` with `user_message_id` and `dry_run: true`, and resolves to `canRewind`, `filesChanged`, `insertions` and `deletions` without changing a file. Without `dryRun` it sends no `dry_run` and resolves to `canRewind` and `skippedLinks`. (scenario `sessions/rewind-files`)
- `{dryRun: false}` sends `dry_run: false` and resolves to `canRewind` and `skippedLinks`, as a call without `dryRun` does. (scenario `sessions/rewind-files-not-dry-run`)
- `rewindFiles` with a message that has no checkpoint, or on a query without `enableFileCheckpointing`, throws `control_request_failed`. (scenario `sessions/rewind-files`)

## Answers to requests from the CLI

Each statement comes from an answer probe ([rule probes](../sdk-parity.md#rule-probes)).

- `rewind_files`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `sessions/probe-wire.control_request-rewind_files`)
