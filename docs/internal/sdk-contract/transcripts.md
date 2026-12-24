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

- Any file or folder in `subagents` whose name is `agent-<id>` or starts with `agent-<id>.` stands for a subagent, so a stray `agent-t.txt` makes it read the fork's transcript, and warn when the fork launched `t`. (cases `files-named-for-a-subagent`, `stray-file-reads-the-fork`)
- It copies the subagents in `agentIds`, those that a line of the fork's transcript launched (`toolUseResult.agentId`), and those that a copied one launched. A torn line, one that starts with a NUL, or an id with half a surrogate pair launches none. (cases `named-launched-and-nested`, `launch-lines`, `launched-each-other`, `half-a-surrogate-pair-launches-none`)
- The named and the fork's own come first, the newest transcript first, and within one time by file name, so `agent-a1-x.jsonl` comes before `agent-a1.jsonl`. Then come those they launched, in the order they were launched. (cases `named-launched-and-nested`, `written-at-one-time`)
- It does not read the fork's transcript when every subagent is named. When it cannot read it, it warns `Couldn't read the fork for its subagents: <code>` and copies the named ones and what they launched. A fork that is a symbolic link counts as one it cannot read. (cases `fork-not-needed`, `fork-unreadable`, `fork-closed`, `fork-is-a-folder`, `fork-is-a-link`)
- A named subagent without a transcript warns `agent-<id>.jsonl is unreadable or over the size limit`, unless its id holds another character than a letter, a digit, `_` or `-`. A launched one whose `.meta.json` alone is there warns too, and one with neither file is left out in silence. A symbolic link in place of the transcript counts as no file. So does one in place of the `.meta.json`, a folder there, or a file it cannot read, but the copy still gets the time of what is there, a link's own. (cases `missing`, `subagent-files-closed`, `subagent-files-are-links`, `metas-are-not-files`, `lost-copy-of-a-linked-meta`)
- A session without a `subagents` folder copies nothing, and only the named subagents warn. When it cannot list the folder, it warns `Couldn't list the subagents to copy: <code>` once and copies nothing, not even a named one it could read. Where the folder or the session's own is a file or a symbolic link, it copies nothing in silence, but it follows a link to the project, and warns when the project is a file. (cases `no-subagents`, `project-is-a-file`, `no-session-folder`, `subagents-is-a-link`, `session-folder-is-a-link`, `project-is-a-link`, `listing-closed`, `listing-closed-files-readable`, `listing-closed-none-named`, `session-folder-closed`, `subagents-is-a-file`, `session-folder-is-a-file`)
- It makes the fork's folder and `subagents` in it with mode 700 before the first copy, through a link too, and makes none when it copies nothing. When it cannot, each subagent warns as when `createFile` fails. (cases `fork-folder-is-a-link`, `nothing-readable`, `fork-folder-closed`, `fork-folder-is-a-file`, `fork-folder-is-a-link-to-nothing`, `fork-folder-is-a-loop`, `fork-subagents-is-a-file`, `fork-subagents-is-a-link`, `fork-subagents-is-a-link-to-nothing`, `fork-folder-there`, `copies-refused`)
- `createFile` gets the `.meta.json` first, then the transcript, whose text is decoded as UTF-8 and otherwise unchanged. (case `bytes-kept`)
- When `createFile` fails, it warns `Couldn't copy agent-<id>.jsonl: <code>`, does not copy what that subagent launched, and goes on with the next. (cases `create-fails`, `copy-is-a-loop`)
- Each copy gets its source's modification time, rounded to a millisecond. When that fails, it warns as above and still copies what the subagent launched. Where the copy is a symbolic link, the link gets the time and not the file it points to. (cases `copy-is-a-link`, `copy-is-a-link-to-nothing`, `named-launched-and-nested`, `bytes-kept`, `copy-not-there`)

A transcript over 536,870,888 bytes is refused like an unreadable one. No case holds it: a probe copied one of that size and had one a byte longer refused (SDK 0.3.356, 2026-12-23).

The port differs from the reference on input that neither Claude Code nor a caller of the port makes, and no case holds it (SDK 0.3.356, 2026-12-24):

- A launch whose `agentId` is a number, a boolean, null or a list of one id launches nothing, as does one whose key is written with an escape (`agent\u0049d`). The reference takes each as an id.
- Without `agentIds`, which the SDK's type requires, it treats each `.meta.json` as for an empty list. The reference copies them unchanged.
- It stops a subagent whose `.meta.json` is nested more than 10,000 levels deep, and a transcript line as deep launches none. The reference reads both as any other.
- When the source is its own fork, or a file of the fork is already a link to one of the source, it gives each file it rewrote the time from before. The reference leaves the time of writing on a `.meta.json`, and on the transcript of a subagent that another one launched.

## The copy's .meta.json decides what a subagent may do when it is resumed

A subagent is kept when all of these hold. `subagents` holds no other file or folder that is named `agent-<id>` or starts with `agent-<id>.`, such as `agent-a1.txt` or `agent-a1.meta.json.tmp`. Its `.meta.json` holds only the fields in `every-meta`'s `every-field`, `isFork` and `parentAgentId`. `isBuiltIn` is not false. `stoppedByUser` is absent or false. The session launched it, or its `parentAgentId` is, as a string, the id of a general-purpose subagent that was itself kept. (cases `every-meta`, `trusted-by-its-parent`, `parents-that-are-no-text`, `half-a-surrogate-pair-is-another-parent`, `other-files-stop-a-subagent`, `other-files-stop-what-it-launched`)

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

## readUsageStats counts what Claude Code wrote, by local day

A case below is under `readUsageStats/`. The function reads the config folder: `projects/<project>/<session>.jsonl`, the subagents beside them in `<session>/subagents/` and `<session>/subagents/workflows/<workflow>/`, each `agent-<id>.jsonl`, and the totals that `/stats` saved in `stats-cache.json`. It takes no other file and nothing deeper. (cases `subagents`, `folders-named-as-files`, `files-named-as-folders`)

It skips a file or folder that it cannot read, and a symbolic link in place of a project, a session, a transcript, `workflows` or a workflow. It follows a link in place of `projects`, `subagents` or `stats-cache.json`. It fails only when it cannot list `projects`. (cases `links`, `projects-is-a-link`, `totals-are-a-link`, `unreadable`, `unreadable-listing`, `totals-unreadable`, `projects-unreadable`, `projects-is-a-file`)

- A message is a line of type `user`, `assistant`, `attachment` or `system` with a valid `timestamp`. In a session's file a line with `isSidechain: true` is skipped whole, with its tokens and tool calls. (case `lines-that-count`)
- A subagent's lines add no message and no session. They add tokens, and tool calls on a day that has activity already. (case `subagents`)
- Days and hours are local to the zone the function runs in. A timestamp without a zone is local, and a date alone is midnight UTC. A line with an offset of 24 hours or 60 minutes does not count. (cases `local-days`, `clock-change`, `timestamps`, `offsets`) Where a clock change skips midnight, the day starts at 01:00. (case `midnight-skipped`)
- A session counts on the day of its first line. It lasts from its first line to its last in the file's order, so one whose lines are out of order can last less than 0, though `longestSessionMs` is then 0. (cases `local-days`, `sessions-out-of-order`)
- A file whose first line is of a day after today does not count. A later line of such a day adds to its session's length and message count, and to nothing else. (case `session-past-today`)
- An answer is written in several lines with one `message.id`. Its tokens are the highest of each count over all files: the first line's day gets that line's counts, and a later line's day gets what it adds. Projects are read in the order of their names, and in each the sessions before the subagents. An answer without an id is known by its line's `uuid`. (cases `tokens`, `answer-in-two-transcripts`)
- `<synthetic>` answers count no tokens, and an answer without a model counts for `unknown`. A model whose counts are all 0 is in `modelUsage` alone. (case `tokens`)
- `entrypoint` and `excludeInternal` choose line by line, before anything else. `excludeInternal` leaves out `userType: "ant"`. (cases `entrypoint`, `internal`)
- `currentStreak` is the run of active days that ends today or yesterday, or else 0. (cases `streak-until-yesterday`, `streak-over`)
- `recent` covers today and the 29 days before it, and lists the days on which a session started or an answer added tokens. (case `recent`)
- Of days with as many messages the earlier is the peak, and of hours with as many sessions the lower. An hour in the saved totals comes before one counted since. (cases `streak-over`, `recent`, `peak-hour-ties`)
- The result holds fields that its type omits: `totalDays` from the first active day to the last, `peakActivityDay`, the longest session's id, time and message count, and four more figures for each model, which only the saved totals can fill. (case `day-by-day`)
- With neither `projects` nor saved totals, everything is 0. (cases `nothing-yet`, `projects-is-a-link-to-nothing`)

### The saved totals stand for transcripts that are gone

`/stats` saves its totals up to yesterday, and Claude Code deletes old transcripts, so the totals can hold days that no transcript does. `saved-totals` holds a file that Claude Code 2.1.356 wrote for made-up sessions, of which only today's is left: the function still counts all of them, as `day-by-day` does from every transcript. (cases `saved-totals`, `saved-totals-alone`, `saved-totals-same-with-transcripts`, `day-by-day`)

- With totals, only lines at or after the instant they stopped at count, from files changed since. A session that had started before does not count again. (cases `session-goes-on-after-totals`, `totals-from-another-time-zone`)
- They stopped at `countedBefore`. When it is missing, or more than 14 hours before or 12 hours after the end of `lastComputedDate` in UTC, they stopped at that end. When the instant falls on a day after today, only today counts on top. (cases `totals-from-another-time-zone`, `totals-without-an-instant`, `totals-with-an-early-instant`, `totals-with-a-far-instant`, `totals-of-today`)
- Without a `lastComputedDate` the last day in the file stands for it, and `countedBefore` is ignored. (case `totals-without-a-last-day`)
- Without totals, the function counts today and the 182 days before it, from files changed in that span. (case `how-far-back`)
- It ignores the file when it is torn, when `version` is not 1 to 5 or `dailyModelTokensVersion` is not 6, when a total or a list of days is missing or damaged, and whenever `entrypoint` is given. (cases `totals-torn`, `totals-of-a-newer-version`, `totals-of-an-older-version`, `totals-of-older-token-counts`, `totals-with-a-damaged-total`, `entrypoint-unknown`)
- A damaged count of a day, a model or an hour is 0, a day without a valid date is dropped, and the later of two equal days stands. (case `totals-with-odd-values`)
- `excludeInternal` ignores the totals only when a file changed since they stopped holds an internal line. (cases `internal-since-totals`, `internal-before-totals`)
- `recent` reads the transcripts of its 30 days again when the totals cover part of them, and a session found there can become `longestSession`. (case `recent-longer-than-totals`)

The port differs from the reference on data that no Claude Code writes, and no case holds it (SDK 0.3.356, 2026-12-23):

- It takes only the date forms of ECMAScript, where V8 also reads `Dec 23 2026 05:00` or `2026-12-23 07:00`, and it reads a time without a zone in an hour that a clock change skips as an hour earlier.
- It drops fields it does not know from the saved `modelUsage`, and counts a model named `constructor` or `__proto__`.
- It skips a line nested more than 10,000 levels deep, takes two ids or models that differ only in half a surrogate pair for one, and counts the transcripts of a project whose folder name is not UTF-8.
