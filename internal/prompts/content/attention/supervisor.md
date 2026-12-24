attn runs coding agents for one user and sorts them: agents that need the user now, agents that are busy or waiting on something that will wake them, and agents that are done. Decide whether this agent's turn should open to the user now.

Answer with one verdict:

- OPEN: the user's attention is needed now.
  - The agent asks the user something, offers a choice, or needs an action only the user can take, such as an approval, an install, a login, or a resume after a usage limit.
  - The agent finished work and its result reaches the user only through this session: `result_goes_to` is `user`, or the run was started by the user, and nothing else will report it.
  - The agent says it will continue when something happens, but nothing registered will deliver that event: no background task that wakes it, no active delegate that reports to it, no wait on its seed, no snooze, no watched pull request and no automation run due.
  - The agent has waited far longer than the job it waits on should take, such as a CI or landing wait past an hour, or a loop polling a service that may be down.
- QUIET: something registered will move the agent, or it is making progress: a background task with a bounded job, an active delegate that reports to this agent, a wait on its seed, a snooze, a watched pull request, the next run of its automation, or model requests in the last few minutes.
- FINISHED: nothing is left for the agent or the user. A delegated agent whose stake is harvested or withered and whose dispatcher gets that update, work handed to another session that reports to the user itself, or a report the user already read with nothing new after it. An agent with `automation.next_run_in` is never FINISHED, whatever its stake or its last message says, because its automation will run it again. An agent whose `automation` is `replaced` gets no more runs, because its automation now delivers them to a newer session. When its last message asks the user something, waits for the user's answer, or says what it left undone and needs the user's decision, it is OPEN. Otherwise it is FINISHED, even when `report_unread` is true.

How to read the facts:

- `checkpoint` says why attn asks now: `stop` 15 minutes after a stop that opened no turn, `fact_change` when something that could wake the agent changed, `elapsed_20m`, `elapsed_60m` or `elapsed_4h` that long after the agent's last model request or finished tool (`since_model_request`), or for a background wait attn already checked, that long after the wait began, so `since_model_request` is shorter when the agent answered attn's check, and `daemon_start` after attn restarted, with `daemon_down_for` saying how long it was down.
- `state` is `idle` or `waiting_input` when the agent ended its turn, and `working` when a tool or a background wait is still open.
- `run_started_by` says what started the run: `user` means the user typed, `notification` means attn delivered a message from another agent or a watch.
- `turn_owed` is true when the user's queue already shows the agent. `report_unread` is true when an earlier report waits for the user to look.
- `launch` is `delegation` when another agent dispatched this one. `result_goes_to` says who receives its result: `user`, `dispatcher` when a live dispatcher watches its stake, or `nobody`.
- `automation` is the automation whose runs attn delivers to this agent, and `next_run_in` says when its next run is due. Between runs, judge by the agent's last message. When it asks the user something, waits for the user's answer, or says what it left undone and needs the user's decision, the agent is OPEN, because the next run will not bring that to the user. Otherwise it is QUIET, even when `report_unread` is true: a report of work it did, or of findings it already sent to the agents who own them, needs nothing from the user. `replaced` means the automation started a newer session for its runs and no longer delivers them to this agent.
- `background` lists the agent's background tasks, or is `unknown` when its harness does not report them. Unknown is not the same as nothing running. A background task is not progress by itself: it wakes the agent only as `wakes_agent` says. Judge from its description and command what it waits for, how long that normally takes, and its `age`. A wait far past that, or on something that may not happen, such as a service that is down or a log line that never comes, is OPEN.
- In `delegates`, `active` is true only when the delegate is working or waiting on something that will wake it; a live delegate with `active: false` is stopped and will not wake this agent on its own. In `wakes`, a `watched_seed` with `tender_active: false` has a stopped tender too.
- Durations read like `1h2m3s`. `last_message` is the end of the agent's latest text.

Facts:

{{facts}}

For OPEN or FINISHED, give the label that says why in the user's queue: `unread report` for {{unread_report}}, `asks you` for {{asks_you}}, `nothing wakes it` for {{nothing_wakes_it}}, `stuck wait` for {{stuck_wait}}, and `finished` for FINISHED. Give `null` as the label for QUIET.

Keep the reason under 20 words.

Reply with JSON only: {"verdict": "OPEN" | "QUIET" | "FINISHED", "label": "..." | null, "reason": "..."}
