# Background tasks

How the SDK at the pin (0.3.353, CLI 2.1.353) reports subagents and background commands. Each statement cites the scenario or probe that shows it.

## The task lifecycle

- A task starts with `system/task_started`: `task_id`, `run_id`, `tool_use_id`, `task_type` (`local_agent` or `local_bash`), `is_backgrounded` and `description`. A subagent adds `spawn_depth`; a command a subagent started adds `parent_task_id` and `owned_by_subagent`, which `sdk.d.ts` does not declare. (`background/subagent-lane`, `background/bash-in-background`, `background/agent-restarts-after-its-command`)
- Each change to the set of background tasks sends the whole set in `system/background_tasks_changed`. In every recording here a task is listed there before its `task_started`, an order `sdk.d.ts` leaves unspecified. (`background/bash-in-background`, `background/agent-restarts-after-its-command`)
- A subagent that runs a tool sends `system/task_progress` with `usage`, `last_tool_name` and a `description` of the step. (`background/task-progress`, `background/foreground-agent-kills-its-bash`)
- A task ends with `system/task_updated`, whose `patch` holds `status` and `end_time`, then `system/task_notification` with `status`, `summary`, `output_file` and, for a subagent, `usage`. Then `background_tasks_changed` drops it from the list. (`background/bash-in-background`, `background/subagent-lane`)
- Three fields `sdk.d.ts` does not declare come with the handback: a subagent's `task_notification` may add `summary_is_report` and `report_message_uuids`, and a `background_tasks_changed` may add `waiting_task_ids`, the subagents waiting on a listed command. (`background/task-progress`, `background/agent-restarts-after-its-command`)
- A background subagent's report starts a new turn on the main thread, with its own `result`. (`background/subagent-lane`, `background/task-progress`)

## A subagent can run again

- A background subagent whose background command outlives it completes, waits in `waiting_task_ids` while the command runs, and when the command ends starts again: a second `task_started` with the same `task_id` and a new `run_id`, then its own `task_updated` and `task_notification` for that run. (`background/agent-restarts-after-its-command`)

## What ends a background task

- When a foreground subagent (`run_in_background: false`, `task_started` with `is_backgrounded: false`) ends, the CLI kills the background command it started: `task_updated` with `status: "killed"`, then `task_notification` with `status: "stopped"`, before the subagent's own completion. (`background/foreground-agent-kills-its-bash`)
- `interrupt()` after the turn's `result` kills a running background subagent the same way, before the interrupt's response. (`background/interrupt-kills-background-agent`)
- With `perTaskStopAffordance: true` in `initialize`, `interrupt()` spares the subagent, which completes and reports. (`background/interrupt-spares-with-stop-affordance`)

## Moving a command to the background

- `backgroundTasks(toolUseId)` for a tool use that is not running returns `false`. (`background/move-to-background`)
- `backgroundTasks()` returns `true` whatever it moved. Before any `task_started` it moves nothing. A foreground command's `task_started` arrives once it has run for a while; a `backgroundTasks()` after it moves the command: `background_tasks_changed`, `task_updated` with `patch: {is_backgrounded: true}`, the call's response, then the tool's result. The command's later end sends `task_updated`, `task_notification` and a new turn. (`background/move-to-background`)

## Answers to requests from the CLI

Each answer probe has the scripted CLI send the request, then a `can_use_tool` that the `canUseTool` callback answers, so a request with no answer by the end of the session is silent rather than late.

- `background_tasks`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `background/probe-wire.control_request-background_tasks`)
