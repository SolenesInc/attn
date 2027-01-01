# Attention queue flow

Attention queue flow brings the user the agent that has waited longest, with priority agents first. As soon as the user deals with that agent, attn moves the user on to the next agent. An agent that stops, or that asks with `attn turn open`, is owed an attention turn. The user closes the turn by settling it, or puts the agent off with a snooze. Auto-settle closes the turn for the user once the user's prompt keeps the agent working. An automation run waits in the automations queue instead, unless the automation joins the attention queue ([automations.md](automations.md)).

- **People:**
  - To switch flows, people use the title bar's switch, the palette's "Turn on the agent queue", or the setting `queue_mode_enabled`.
  - People go to an agent with `session.jumpToWaiting`, by pressing the "waiting" line or a row, or with `session.prev` and `session.next`, which walk the whole attention queue. In attention queue flow, `terminal.focusUp` and `terminal.focusDown` also step through the attention queue from the first or last tile of a desktop. `session.nextRun` goes to the automation run that has waited longest, with priority runs first.
  - To act on an attention turn, people use `session.settle`, `session.snooze`, and `session.priority`, their palette commands, or a row's buttons and menu. In the palette's agent list, those three shortcuts act on the highlighted agent ([palette.md](palette.md)). The palette also lets people unsnooze an agent.
  - A snooze can also wait for work instead of a time with "Wait until…" ([garden.md](garden.md)).
  - Home and asks have controls of their own ([home.md](home.md), [asks.md](asks.md)).
  - People turn auto-settle on with the palette's "Turn on auto-settle" or in **Settings → Attention queue**. Auto-settle shows its countdown as a chip on the tile's header and a mark on the row. Pressing `session.cancelCountdown` or the chip stops the countdown.
  - **Settings → Attention queue** also holds "Quiet notifications in the queue", "Put the crew in the queue", "Show hidden sessions in the queue" ([shared-codex.md](shared-codex.md)), and Sounds. **Settings → Decision** turns the attention supervisor on or off and holds its models.
  - In their own shell, people run the `attn session` commands listed under Agents, and `attn brout` for the decision models.
- **Agents:** agents run `attn turn open`, `attn turn settle`, `attn session snooze`, `attn session unsnooze`, `attn session priority`, and their MCP tools.
  - The orchestration reference of the `attn-workflow` skill tells an agent when to open an attention turn, and the note under the inbox in a quiet run tells the agent that the run owes no turn.
  - `attn agent list` and `attn session list --tree` show who is owed a turn, and `attn state explain` shows the attention supervisor's last verdict.
  - Any program can ask the decision models over HTTP at `brout.listen`.
- **Triggers:** attn updates attention turns when an agent stops, needs approval, or ends, when a snooze ends, when an auto-settle countdown finishes, or when the attention supervisor acts.

## Differs

- **Desktop flow:** attention turns still open and are kept, but in the app people can settle only turns in the automations queue, and can snooze nothing. `session.jumpToWaiting` goes to the agent that has waited longest for an answer or an approval, or whose state is unknown, with priority agents first. It never goes to an idle agent. Settling a turn does not move the user. Auto-settle still settles turns.
- **Who is in the attention queue:** shells and bot chats are never in the attention queue. Crew members are included while `queue_crew_enabled` is on. A delegate on the same desktop as its dispatcher has no row of its own.
- **An unseen document:** if an agent opened a document off screen, `session.jumpToWaiting` opens that document before going to any agent ([desktops.md](desktops.md)).
- **Moving on:** after an attention turn closes, attn moves the user to a waiting priority agent first, otherwise to the turn after the closed one, and otherwise home. After an automation run's turn closes, attn moves the user to the next turn in the automations queue first. A turn that the agent settled itself, that a retry of a failed launch closed, or that belongs to an offline agent, does not move the user.
- **Closing an agent:** in attention queue flow, closing the agent on screen from the app moves the user to the head of the attention queue, or leaves the user in place when nobody is waiting. Closing an automation run moves the user on as settling it does. Running `attn agent close` never moves the user.
- **The end of a snooze:** a snooze ends early when the agent's process ends or its state becomes unknown.
- **Queue v2** (`queue_v2_enabled`, needs attention queue flow): an agent has one place while it owes a turn or has an open ask, and an open ask with no agent left has its own. The agent's tile shows its asks one at a time in place of the terminal or chat. People step along its track by pressing it, with `]` and `[`, or from the palette. Answering or dismissing an ask moves the user to the agent's next ask, then to the agent while it owes a turn or waits for an approval, then on. An answer settles no turn. Settling with a question open shows the question instead. The phone's Queue does the same without an Asks section, and ✓ on a chat or a terminal settles. After a chain's last waiting turn, attn goes to the head of the queue.
- **Quiet notifications:** quiet notifications are on by default and apply only in attention queue flow. A run started by a ring owes no attention turn unless the agent needs approval, its state is unknown, the run failed, or the agent asked with `attn turn open`. When a run started by a ring begins, attn also takes away the agent's older turn, unless Queue v2 is on, the agent opened that turn itself, or that turn answers a quick capture.
- **Auto-settle:** only the user's own input arms auto-settle, never a ring. Auto-settle waits 30 seconds and then counts down for 15 seconds, unless the settings specify other times. Typing or moving the pointer pauses auto-settle, and after 5 quiet seconds the current phase, whether the wait or the countdown, starts over. If the agent stops, the countdown ends.
- **Who may snooze:** an agent may snooze itself and the agents below it in its agent chain. The chief may snooze any agent in its profile, and so may a shell outside attn. Priority has no such restriction.
- **Restart:** attention turns, snoozes, priority, an agent's own request for a turn, and the attention supervisor's verdicts survive a daemon restart. A running auto-settle countdown does not.
- **Outposts:** an agent on an offline outpost still has a row, but does not count as waiting. Its attention turn can be neither settled nor snoozed, and moving on skips that agent. An outpost forwards questions for the decision models to the home, and returns 503 while it cannot reach the home.
- **Profiles:** each profile has its own attention queue. The flow, auto-settle, and the other settings described here are shared across all profiles.
- **Linux:** playing sounds requires `pw-play` or `paplay` on the app's `PATH`, and Settings says when it finds neither. attn plays no sounds while a Mac is locked, but does not detect a locked Linux screen.
- **Sounds:** sounds are off by default. When several changes happen at once, attn plays one sound, picking the first in this order: approval, error, ask, owed turn, and delegation. Another sound within 250 ms does not play, and anything that was already waiting when the app connected plays no sound. Until the user changes the individual settings, approvals and errors always play a sound, asks and owed turns play a sound while the window is unfocused, and a finished delegation or automation run plays no sound. In desktop flow, the sound for an owed turn plays only when an agent starts to wait for the user's input. `desktop_audio_channels` can also give each sound its own file and volume.

## The attention supervisor

The attention supervisor judges agents that rest quietly and opens an attention turn for an agent that needs the user. It is on unless the user turns `attention_supervisor` off in **Settings → Decision**. When its fixed rules cannot decide, it asks the decision models, or the agent's own Standard tier model while the routing list is empty or gives no answer.

- The attention supervisor looks at a quiet agent 15 minutes after the agent stops, and looks at an agent with a long run or a background wait after 20 minutes, 1 hour, and 4 hours. It skips crew members and bots.
- When the attention supervisor judges that a stopped agent needs the user, it opens an attention turn at once. A delegate whose dispatcher is still running is the exception: the dispatcher receives a notice instead, and the turn opens only if the dispatcher does not respond. A delegate that asks the user something gets its turn at once.
- An agent that seems stuck in a background wait, or that seems finished, receives a notice first. If the agent makes no model request for 5 minutes after that notice, attn opens the attention turn or marks the agent finished. Neither that 5-minute wait nor a look at a long wait falls due sooner than 5 minutes after the daemon starts.
- An agent marked finished gets a "finished" chip on its tile. Settling that agent closes its session, and the ledger can resume that session ([ledger.md](ledger.md)). The attention supervisor closes a finished delegate on its own only after the seed the delegate worked on is closed.
- While `attention_supervisor` is off, attn asks no model. It still writes the verdicts that its fixed rules reach to the log, and acts on them only to close the finished workers of a bot.
- `attn debug attention` shows what the attention supervisor did.

## Traps

- The checks settle every owed attention turn on the instance and end every snooze. Do not run the checks on an instance where you keep agents for other work.
- An agent is owed an attention turn as soon as it starts, before any prompt. Each prompt ends with another turn, so settle the agent again before any step that expects no owed turn.
- Typing into an agent does not close its attention turn.
- An agent cannot settle an attention turn that opened because the agent stopped. An agent can settle a turn that it opened itself.
- Pressing the settle key on an agent that is owed no turn jumps to the head of the attention queue. A jump after pressing the settle key can therefore mean that the turn was already closed.
- With no countdown on screen, pressing `session.cancelCountdown` keeps the next attention turn of the agent on screen. A stray press shows "Turn kept" later, and a second press undoes it.
- `wsctl input` counts as the user typing: it arms auto-settle and pauses a countdown.
- The palette calls the attention queue "the agent queue", and the list of shortcuts calls attention queue flow "queue mode" beside `session.prev` and `session.next`. The palette also says "Clear priority" where the row's menu says "Unmark priority", and both do the same thing.
- The mock agent reads its inbox faster than a real agent does, so the note about a quiet run can be missing from what the mock agent prints. The run is still quiet.
- `attn turn` works only for the agent that calls it. Run from a shell outside attn, `attn turn` fails with `session : no monitor runs it`, so drive it through the mock agent.
- `brout.listen` defaults to `127.0.0.1:7979`, where a brout process the user runs may already be listening. Set `brout.listen` to `127.0.0.1:0` before you add a routing entry, and read the actual address from `brout.state`. attn serves that address only while the routing list has an entry.

## By hand

- **The attention supervisor:** this check needs a stand-in for the supervisor's model and 15 minutes.
  - Copy the HTTP server from the check for the decision models. That server picks the last choice of each question, so change it to answer `OPEN` to the question `verdict`. Point a provider at the server with `attn brout apply`, and leave `attention_supervisor` on.
  - The attention supervisor judges only an agent stop that owes no turn. In attention queue flow, settle a mock agent, send that agent a message with `attn agent msg`, and leave the agent alone.
  - After 15 minutes, `attn state explain <id>` includes a "latest verdict" line, the agent is owed an attention turn, and its tile shows a chip whose tooltip says "Opened by the supervisor".
  - To check the finished mark, make the stand-in server answer `FINISHED`. Because a mock agent answers the supervisor's notice with a new run, the "finished" chip appears only after a second look, 15 minutes later. Pressing `session.settle` then closes the session.
- **An approval or an unknown state:** the mock agent produces neither state. Use a real harness in a scratch home, as [agent-tools.md](agent-tools.md) describes, and let the agent ask for a permission during a run started by a ring. The agent is owed an attention turn even though quiet notifications are on.
- **An offline outpost:** pair an outpost as [outposts.md](outposts.md) describes, with an agent on that outpost that is owed an attention turn, and take the outpost offline as that card says. The agent's row stays, the count of waiting agents drops by one, and `session.jumpToWaiting` skips the agent. A countdown that was running reports that the host is unreachable.
- **The countdown key on macOS:** press the real keys for `session.cancelCountdown`, which reach the app through File → "Stop Countdown". `bridge key` does not go through the menu. The chip changes to "Turn kept".
- **Sounds on a Mac, and Linux without a player:** on a Mac, press a Test button in Settings and listen. On Linux, start the app with a `PATH` that has neither `pw-play` nor `paplay`. Settings then says under the switch that it found no player.
