# Errors

How the SDK at the pin reports failed requests, refusals, fallbacks and a failing CLI. Each statement cites the scenario that shows it. A scenario marked scripted runs the scripted CLI, because the real CLI sent no such frame against the fake API; its frames copy the shapes of real recordings or cite their `sdk.d.ts` declaration.

## Retried requests

- A 429 or 529 from the API yields `system/api_retry` with `error`, `error_status`, `attempt`, `max_retries` and `retry_delay_ms`, and the retried request's answer ends the turn as usual. (`errors/rate-limit-429`, `errors/overloaded-529`)
- A 429 that carries the `anthropic-ratelimit-unified-*` headers yields no `rate_limit_event`. (`errors/rate-limit-429`)
- The SDK yields a `rate_limit_event` the CLI writes as it is, with its `rate_limit_info`, ahead of the turn's error frames. (`errors/rate-limit-event`, scripted)

## Sign-in

- A rejected API key ends the turn with a synthetic `assistant` message: model `<synthetic>`, `error: "authentication_failed"` and `api_error_status: 401`. The `result` that follows has `is_error: true` and `terminal_reason: "api_error"`. (`errors/unauthorized-401`)
- A signed-out CLI's `assistant` error has the same shape with `api_error_status: null`. (`errors/signed-out`, scripted)
- The SDK yields each `auth_status` frame as it comes: `isAuthenticating: true` with `output` lines while the sign-in runs, then `isAuthenticating: false` with `error` when it fails. (`errors/auth-status`, scripted)

## How an error turn ends

- An error `result` comes after the error `assistant` message. The SDK yields both, ends stdin, and the CLI exits 1; the query then throws `error_result`. (`errors/unauthorized-401`, `errors/refusal-retried-then-refused`)
- Informational frames yielded after an error `result`, such as `active_goal`, `system/session_writes_lost` and `system/plugin_install`, preserve the `error_result` classification when the CLI exits 1. (`errors/error-result-across-informational`, scripted)
- A model-less `result` (`subtype: "success"`, `num_turns: 0`, `result: ""`) after an error `result` preserves the `error_result` classification on a non-zero exit, whereas a subsequent real turn (`assistant` and `result`) clears it back to `process_exited_nonzero`. (`errors/error-result-across-model-less-turn`, `errors/error-result-cleared-by-next-turn`, scripted)
- The throw follows the exit code, not the result: when the CLI exits 0 after an error `result`, the query ends without an error. (`errors/signed-out`, scripted)
- A CLI that exits non-zero without a `result` makes the query throw `process_exited_nonzero` with its `exitCode`, after yielding what the CLI wrote before. (`errors/unknown-flag-exit`, `errors/exit-mid-turn-with-stderr`, scripted)

## Stderr

- `Options.stderr` gets each chunk the CLI writes to stderr, newline included. (`errors/unknown-flag-exit`, `errors/exit-mid-turn-with-stderr`, scripted)
- An unknown flag passed through `extraArgs` makes the CLI write an unknown-option error to stderr and exit 1 before it answers `initialize`. (`errors/unknown-flag-exit`)

## Refusals

- A first refusal is retried once on the same model: the CLI yields `system/informational` and a synthetic user message, and an answer to the retry ends the turn as usual. (`errors/refusal-stop`)
- A second refusal, with no fallback, yields `system/model_refusal_no_fallback` with `original_model`, then a synthetic `assistant` message with `error: "invalid_request"` and `stop_reason: "refusal"`, then an error `result` with `stop_reason: "refusal"`. The CLI exits 1. (`errors/refusal-retried-then-refused`)
- With `CLAUDE_CODE_REFUSAL_FALLBACK_CATCH_ALL=1` in the settings' `env`, the second refusal falls back instead: `system/model_refusal_fallback` with `original_model`, `fallback_model` (`claude-opus-5`; the scenario sets no `fallbackModel`) and `trigger: "refusal"`, then the fallback model's answer, whose `assistant` message lists the refused message's uuid in `supersedes`. (`errors/refusal-fallback`)

## A fallback model

- `Options.fallbackModel` reaches the CLI as `--fallback-model=<model>`. When the main model's request gets a 404 `not_found_error`, the CLI yields `system/model_fallback` with `original_model`, `fallback_model` and `trigger: "model_not_found"`, a kind `sdk.d.ts` does not declare, and the fallback model answers. (`errors/model-not-found-fallback`)

## Lost session writes

- The SDK yields `system/session_writes_lost` as the CLI writes it, here after the turn's `result`. (`errors/session-writes-lost`, scripted)
