Attn's Rust Claude Agent SDK port now matches the pinned TypeScript SDK (`0.3.356`) across six edge cases found in the December 31 Astra audit, and the obsolete ban on inspecting the upstream SDK source is removed from the parity docs and skill.

### What works differently

- **Permission callbacks keep full upstream context.** Tool permission requests now pass all recognized upstream context fields through to `canUseTool` (including reason codes, ask-only flags, prompt copy, sandbox and protected-file details, external symlink targets, warnings, and remote folder metadata) with upstream's exact boolean and string gating, without changing Attn's existing approval policy or UI.
- **Process completion no longer waits on leaked stderr pipes.** After the CLI exits and stdout ends, the process driver waits at most 200 ms for stderr to finish draining before releasing the pipe and delivering exit (matching upstream's 200 ms drain window instead of waiting indefinitely on a detached child holding stderr).
- **Partial stderr streams promptly and exit errors retain a diagnostic tail.** Stderr chunks are decoded incrementally as UTF-8 and delivered as they arrive rather than buffering until a newline, and non-zero exit errors now carry a bounded 2,048-byte stderr tail (with internal `cli_exit_cause=` lines stripped).
- **Error-result classification survives informational post-turn frames.** Trailing frames such as post-turn summaries, active goals, lost-write notices, plugin install notices, and model-less turns no longer erase `error_result` classification on a non-zero exit; a subsequent real turn still clears it to `process_exited_nonzero`.
- **Empty environment defaults and malformed control responses match upstream.** Empty `CLAUDE_CODE_ENTRYPOINT`, `CLAUDE_AGENT_SDK_VERSION`, and `BUN_ENABLE_CRASH_REPORTING` entries now fall back to defaults in the generic port (while Attn's explicit `CLAUDE_CODE_ENTRYPOINT=attn` identity stays unchanged), and a `control_response` with a null or missing `response` now settles pending control calls and ends the query with `TypeError` instead of hanging.

### Boundaries

- Terminal Claude Code sessions do not use this driver; process-pipe fixes apply to headless tasks, spares, and direct SDK callers, while shared core permission, error-result, and control-response behavior also applies to Claude chats.
- Six scripted scenarios recorded on pinned SDK `0.3.356` now guard these behaviors in the parity corpus alongside targeted Rust driver tests for pipe timing, split UTF-8 streaming, and undeclared frames.
