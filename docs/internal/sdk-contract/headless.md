# Headless

How the SDK at the pin (0.3.353, CLI 2.1.353) runs the queries attn makes without a chat: model discovery, the one-shots, the vision check and the warm spare. Each statement cites the scenario or test that shows it. These runs keep the parity base environment; production's spare sets `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1` too.

Without that variable, as one-shots and the vision check run, a query with no `title` sends the model a second request that asks for a session title and carries the prompt, and a third when the reply is not a title. `title` skips it, so both pass one and ask the model once. (`TestARealClaudeOneShotAsksTheModelOnce`, `TestVisionCheckOnRealClaudeAsksTheModelOnce`, built with `-tags realclaude`, on CLI 2.1.353; in the land gate, `TestOneShotsAnswerAsTheHeadlessRecordingsShow` and `TestVisionCheckAnswersAsTheHeadlessRecordingShows` check the initialize request carries a `title`)

## Discovery

- `startup()` with no prompt, `tools: []`, `strictMcpConfig`, no MCP servers and `persistSession: false` spawns with `--tools= --strict-mcp-config --no-session-persistence` and writes only `initialize` to stdin. (`headless/discovery`)
- `initializationResult()`, `supportedModels()` and `accountInfo()` answer from the `initialize` answer without another control request. `supportedModels()` lists `default`, `opus`, `fable`, `sonnet` and `haiku`. (`headless/discovery`)
- `close()` ends stdin, and the CLI exits 0 having sent the model nothing. (`headless/discovery`)
- Discovery sends no `get_settings`, because no public method does; the port's `Settings` is the attn addition that sends it ([sdk-parity.md](../sdk-parity.md)). (`headless/discovery`)

## One-shots

- A string prompt with `maxTurns: 1`, `effort: "low"`, `model: "haiku"`, a string `systemPrompt`, `tools: []`, `settingSources: []`, `strictMcpConfig`, `permissionMode: "dontAsk"` and `persistSession: false` spawns with `--effort=low --max-turns=1 --model=haiku --tools= --setting-sources= --strict-mcp-config --permission-mode=dontAsk --no-session-persistence`. The system prompt travels in `initialize` as `systemPrompt`. (`headless/one-shot-text`)
- `query()` writes the prompt right after `initialize`, before the answer. (`headless/one-shot-text`)
- With no tools, the one request to the model offers none, and the reply ends the run with `result` `success`. (`headless/one-shot-text`)
- `outputFormat` with a JSON schema adds `--json-schema=<schema>` and sends the schema in `initialize` as `jsonSchema`. The CLI offers the model a `StructuredOutput` tool; when the model calls it, the `result` carries the input as `structured_output`, with `stop_reason: "tool_use"` and `num_turns: 2`. (`headless/one-shot-output-schema`)

## Vision check

- An image block in a stream prompt reaches the model unchanged, as a base64 `image` block beside the text block, and one reply ends the run. (`headless/vision-check`)

## The spare

Q5 decides how attn keeps a warm spare. Each shape is recorded:

- Today's spare maps to `startup()` with the spare options and a fixed system prompt, then `setModel()` before the prompt. The system prompt is fixed at spawn in `initialize`; `set_model` goes to stdin after the `initialize` answer, and the request uses the model it names. (`headless/spare-startup`)
- Option (a), a cold `query()` per use: the model is argv `--model=haiku`, the system prompt is in `initialize`, and the run is a one-shot. (`headless/spare-cold-query`)
- Option (b), `prewarm()` then `claim()`: the CLI spawns with `--await-claim`, answers `initialize` and writes `system/ui_invalidate`. The claim sends `claim_session` with the work folder and the appended system prompt, then `set_model` for the claim's model, then the prompt; `claimed` resolves to the session id, the work folder, `sdkMcpSettled` and how long the spare was parked. The port leaves prewarm and claim out (D6), so this shape needs Q5's answer before it is ported. (`headless/spare-prewarm-claim`)
