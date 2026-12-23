# Transcript functions

What the SDK's functions that read transcripts without Claude Code make of them. Each statement cites the case that shows it, a made-up transcript with the reference's answer: `corpus/transcripts/<function>/<name>.json`. [sdk-parity.md](../sdk-parity.md#transcript-functions) says how the cases are recorded and compared.

## copyTranscriptForFork copies lines as they are, but for these

A case below is under `copyTranscriptForFork/`.

- Every line keeps its bytes: blank lines, `\r\n`, text that is not JSON, and invalid UTF-8. A last line without a newline gets one. An empty transcript gives an empty copy. (cases `no-options`, `empty`, `rewritten-text`)
- A `file-history-delta` line is dropped, and a `file-history-snapshot` keeps no backups: `trackedFileBackups: {}`. (case `file-history`)
- A `worktree-state` line gets `worktreeSession: null`. The last path it named above the cut is `leftWorktree`, unless a later line had left it. (cases `worktree-entered`, `worktree-left`)
- A `bridge-session` line is followed by one that closes it: `bridgeSessionId: ""` and `lastSequenceNum: 0`. One whose id is empty already is dropped. (case `bridge`)
- `withoutNames` drops `custom-title`, `ai-title` and `agent-name` lines. `agent-color` and `tag` stay. (case `without-names`)
- A torn line that names a kind above is dropped too. (cases `bridge`, `without-names`)
- `plan` renames the last `"slug":"<from>"` of a line's text, and no other field that holds the plan's name. A line rewritten for one of the reasons above keeps its slug. (case `plan`)
- A line that is rewritten or added is written as `JSON.stringify` writes the parsed line: integer keys first, the later of two equal keys, `1.50` as `1.5`, `1e999` as `null`, invalid UTF-8 as U+FFFD. (case `rewritten-text`)

## The cut is the first line that holds the message's uuid

- `before` cuts at the first line whose text holds `"uuid":"<before>"`, and copies no line from there on; only its state lines come back at the end (below). A uuid that no line holds, or one written with a space after the colon, cuts nothing: `wasCut` is false. (cases `cut`, `cut-unknown`, `cut-spaced`)
- When the cut message hangs from another branch than the last message kept, the copy gets a `last-prompt` line with `leafUuid` the cut message's parent, `explicit: true` and `rewound: true`, so a resumed fork goes on from there. A parent that is no message stands where the message above it does. (cases `cut-on-another-branch`, `cut-under-an-attachment`, `cut-under-the-last-message`)
- A cut message that starts a conversation gives `leafUuid: null`, but only when a line above it is of the same session. A torn line that starts with `{"parentUuid":` counts as one without a session. (cases `cut-at-a-new-start`, `cut-at-a-new-start-of-another-session`, `cut-at-a-new-start-after-a-torn-line`)
- A `last-prompt` line with `explicit: true` in the source has moved the conversation already, so a cut there adds none. One with `rewound: true` moves it even to a message the transcript does not hold, and then the cut adds the line. (cases `cut-after-a-rewind`, `cut-after-a-rewind-to-the-start`, `cut-after-a-rewind-to-no-message`)
- The line's `sessionId` is that of the last line kept with a `parentUuid`. A torn line that starts with `{"parentUuid":` leaves the `last-prompt` line without one, and any other torn line does not. (cases `cut-on-another-branch`, `cut-after-a-torn-line`, `cut-after-a-line-torn-after-its-type`)
- `endAtCut` still adds that line, but none of the state lines below. (case `cut-on-another-branch-no-states`)

## The copy ends with the state lines a resumed session looks up

- Four kinds are state that a resumed session looks up by its own session id: `tools-used` with a list of `tools`, `content-replacement` with a list of `replacements`, `atis-latch` with an `atis` of printable ASCII and no spaces, each with a `sessionId`, and `api-request-route`. No other kind is carried over. (cases `every-line-kind`, `states-that-are-not`)
- They are written again under `sessionId`, those from after the cut too, each once and in the order each was last seen. Two states are equal when they differ in the session alone. (cases `one-session`, `equal-states`, `cut`, `every-line-kind-after-the-cut`)
- A source of one session also gets the states from after the cut under its own id. A source of several gets every state under each of its sessions. (cases `cut`, `two-sessions`)
- A message with `parentUuid: null` starts the conversation again: the earlier sessions, and the states of other sessions than its own, no longer count. A `compact_boundary` does not. (cases `new-root`, `compacted`)

### The kinds of line tried

The cases `every-line-kind` and `every-line-kind-after-the-cut` hold one line of every kind that `sdk.d.ts` or a recording's transcript names. The kinds are:

| Lines | Kinds |
| --- | --- |
| Messages and the lines between them | `user`, `assistant`, `progress`, `summary`, `task-summary`, `last-prompt`, `queue-operation`, `call-started`, `relocated` |
| `system` | `api_error`, `compact_boundary` (case `compacted`), `informational`, `local_command`, `model_fallback`, `model_refusal_fallback`, `model_refusal_no_fallback`, `stop_hook_summary` |
| `attachment` | `agent_listing_delta`, `auto_mode`, `budget_usd`, `command_permissions`, `context_sections`, `date`, `deferred_tools_delta`, `deferred_tools_record`, `dynamic_skill`, `environment`, `goal_status`, `hook_additional_context`, `hook_blocking_error`, `hook_deferred_tool`, `hook_stopped_continuation`, `hook_success`, `max_turns_reached`, `model`, `output_style`, `output_style_instructions`, `prompt_snapshot`, `queued_command`, `remote_session_change`, `session_context`, `skill_listing`, `structured_output`, `total_tokens_reminder` |
| The session's own | `agent-color`, `agent-name`, `agent-setting`, `ai-title`, `attribution-snapshot`, `bridge-session`, `cost-state`, `custom-title`, `file-history-delta`, `file-history-snapshot`, `mode`, `permission-mode`, `plan`, `pr-link`, `speculation-accept`, `tag`, `worktree-state` |
| Requests and state | `api-request`, `api-request-blob`, `api-request-route`, `api-request-shape`, `atis-latch`, `content-replacement`, `tools-used` |
| Made up | `no-such-kind` |

## copySubagentsForFork chooses and orders the subagents

A case below is under `copySubagentsForFork/`. A session's subagents are in `<session>/subagents/` beside its transcript, each `agent-<id>.jsonl` with an optional `agent-<id>.meta.json`.

- It copies the subagents in `agentIds`, those that a line of the fork's transcript launched (`toolUseResult.agentId`), and those that a copied one launched. A torn line, or one that starts with a NUL, launches none. (cases `named-launched-and-nested`, `launch-lines`, `launched-each-other`)
- The named and the fork's own come first, the newest transcript first, and within one time by file name, so `agent-a1-x.jsonl` comes before `agent-a1.jsonl`. Then come those they launched, in the order they were launched. (cases `named-launched-and-nested`, `written-at-one-time`)
- It does not read the fork's transcript when every subagent is named. When it cannot read it, it warns `Couldn't read the fork for its subagents: <code>` and copies the named ones. (cases `fork-not-needed`, `fork-unreadable`)
- A named subagent without a transcript warns `agent-<id>.jsonl is unreadable or over the size limit`, unless its id holds another character than a letter, a digit, `_` or `-`. A launched one whose `.meta.json` alone is there warns too, and one with neither file is left out in silence. (case `missing`)
- A session without a `subagents` folder copies nothing. (case `no-subagents`)
- `createFile` gets the `.meta.json` first, then the transcript, whose text is decoded as UTF-8 and otherwise unchanged. (case `bytes-kept`)
- When `createFile` fails, it warns `Couldn't copy agent-<id>.jsonl: <code>`, does not copy what that subagent launched, and goes on with the next. (case `create-fails`)
- Each copy gets its source's modification time, rounded to a millisecond. When that fails, it warns as above and still copies what the subagent launched. (cases `named-launched-and-nested`, `bytes-kept`, `copy-not-there`)

A transcript over 536,870,888 bytes is refused like an unreadable one. No case holds it: a probe copied one of that size and had one a byte longer refused (SDK 0.3.356, 2026-12-23).

## The copy's .meta.json decides what a subagent may do when it is resumed

A subagent is kept when all of these hold. Its `.meta.json` holds only the fields in `every-meta`'s `every-field`, `isFork` and `parentAgentId`. `isBuiltIn` is not false. `stoppedByUser` is absent or false. The session launched it, or its `parentAgentId` is a general-purpose subagent that was itself kept. (cases `every-meta`, `trusted-by-its-parent`)

| Subagent | `finished` | Its `.meta.json` in the fork | Case |
| --- | --- | --- | --- |
| kept, `general-purpose` or `isFork: true` | true | its own, with `agentType: "general-purpose"` and without `isFork` | `every-meta` |
| kept, `general-purpose` or `isFork: true`, without a `parentAgentId` | not true | none | `every-meta` |
| kept, another type with `isBuiltIn: true` | true | its own | `every-meta` |
| any other of type `Explore`, `Plan` or `web-fetch` with `isBuiltIn: true` | true | `agentType`, `isBuiltIn`, `finished`, `requireCanUseTool: true`, and `stoppedByUser`, true only if it was | `read-only-agents` |
| the same | not true | `agentType`, `isBuiltIn`, `requireCanUseTool: true`, `stoppedByUser: true` | `read-only-agents` |
| any other | true | `finished`, `requireCanUseTool: true`, `stoppedByUser: true`, and `stoppedForCopy: true`, which is left out when the user had stopped it: `stoppedByUser: true` without `stoppedForCopy: true` | `every-meta` |
| any other | not true | `requireCanUseTool: true`, `stoppedByUser: true` | `every-meta` |

The last four also keep `toolUseId` and `parentAgentId`. The field names and the three types are what 2,319 names and 14,794 types from `sdk.d.ts`, the recordings and the transcripts showed (probes, SDK 0.3.356, 2026-12-23).
