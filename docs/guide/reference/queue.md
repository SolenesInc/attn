# Queue flow

In queue flow, Attn removes the need to pick the next agent to prompt. Attn
takes you to the next agent that needs you, and repeats that until all of them
are settled and doing their work.

The loop has three steps:

1. Attn shows you the agent that has been waiting the longest.
2. You prompt the agent, then settle it with Cmd+Shift+E (Ctrl+Alt+E on Linux).
3. Attn takes you to the next agent waiting for you, and the loop starts again at step 1.

![The queue loop: Attn shows the agent waiting the longest, you prompt it and settle it, and Attn moves to the next agent waiting, or Home when nobody is](../diagrams/queue-loop.svg)

A [one-minute video](https://attn.codes/queue-flow/) shows the loop with five
agents.

Driving agents costs humans effort. We make impactful decisions much more often
than before, so cutting the number of decisions saves mental energy. Queue flow
cuts decisions: you stop asking yourself which agent to go to next, and
Attn picks the agent for you.

We've seen this way of working increase throughput a lot.

## Turning it on

Open the command palette with Cmd+Shift+K (Ctrl+Alt+K on Linux) and run "Turn on
the agent queue", or click the flow toggle ("Switch to queue flow") at the top
of the sidebar. Either one also turns the queue off again. The sidebar changes shape: below
Home and your crew, the agents waiting for you are listed oldest first.

## Turns

In queue flow, every agent is either working or waiting for you. While an agent
works, it is the agent's turn. When the agent finishes or asks you something, it
is your turn, and the agent is owed a turn. When you settle the agent, the turn
goes back to the agent.

The "N waiting" line at the top of the queue counts how many agents are waiting
for you. Agents on an [outpost](using-outposts.md#work-while-an-outpost-is-offline)
that Attn can't reach are counted apart, as in "2 waiting · 1 unreachable", and
listed after the rest. Click the line, or press Cmd+J (Ctrl+Shift+J on Linux), to
go to the agent at the top of the queue. The role chips above the line (All, Builders and so on) narrow the line and the list to the roles you pick. Click several chips to see those roles together, click a chip again to drop it, or click All to see everyone. With a chip chosen, clicking the line opens the oldest turn of those roles, while Cmd+J still goes to the top of the whole queue.

Closing the agent on your screen moves you the same way, as if you had pressed
Cmd+J. If nobody is waiting, you stay where the close leaves you. You also stay
where you are when you close another agent from its row, a shell, or one of two
tiles that show the same agent. The exception is an agent of
[the automations queue](#the-automations-queue): closing it walks that queue,
as settling it does.

## Settle

You can settle an agent:

- Directly, with Cmd+Shift+E (Ctrl+Alt+E on Linux), the ✓ on its row in the
  sidebar, or "Settle this agent" in the command palette.
- Automatically, with auto-settle. Auto-settle is off by default. Turn it on in
  **Settings → Attention queue** ("Settle a turn once you have steered the agent"),
  or run "Turn on auto-settle" from the command palette. You set how long the
  agent must keep working before the countdown starts, and how long the
  countdown runs. The agent's tile header shows the countdown, and the agent's
  sidebar row shows it when the agent isn't on screen. Cmd+. (Ctrl+Shift+. on
  Linux) stops the countdown.
- With a snooze.

![Turns: it is the agent's turn until it finishes or asks you something, then it is your turn until you settle it](../diagrams/turns.svg)

Settling takes you to the next agent waiting for you, or Home when nobody is.
Cmd+Shift+E on an agent that is working takes you to the front of the queue.

A snooze settles an agent for a period of time. Use it when you don't want to
close the agent but can't make a decision yet. Four controls open the snooze choices: Cmd+Shift+S (Ctrl+Alt+S on Linux), the snooze button on the agent's row, "Snooze this agent…" in the command palette, and **Snooze** (or `s`) on one of the agent's asks in Asks. The choices are 30 minutes, an hour, 2, 4 or 8 hours, or until
tomorrow, Saturday or Monday at 9:00. Snoozed agents wait at the end of the full
agent list ("N more agents" in the sidebar, or Cmd+Shift+A, Ctrl+Alt+A on
Linux), each with the time its snooze ends. To unsnooze an agent, click the unsnooze
button on the agent's row, press **Wake** (or `s`) on one of its asks in Asks,
or open the agent and run the unsnooze command from the command palette.
A snooze ends early if the agent's process exits or Attn loses track of the
agent's state.

A snoozed agent's open asks snooze with it. They leave the asks button's count
and Home, wait under **Snoozed** at the end of the list in Asks with the time the
snooze ends, and send no phone notification. The agent's own row and tile still
mark its asks. When the snooze ends they count again. The phone app still lists
them with the other open asks, except with [Queue v2](#queue-v2).

## The automations queue

Runs of an automation whose `join_queue` is off wait in a second queue, the
automations queue, with the agents they delegate to. Each agent waits in at
most one of the two queues. [Automations](automations.md#two-queues) says how to
turn `join_queue` off.

You visit the automations queue on purpose, and it sends you back to the queue:

1. Press Cmd+Shift+J (Ctrl+Alt+J on Linux) to open the oldest turn the
   automations queue owes you, in either flow. When it owes none, the key does
   nothing.
2. Prompt the agent, then settle it with Cmd+Shift+E (Ctrl+Alt+E on Linux), or
   close it. In queue flow, Attn opens the next turn the automations queue owes.
   In desktop flow, you stay where you are.
3. In queue flow, after the last of those turns, Attn takes you to the oldest
   turn of the queue, or Home when the queue owes nothing.

Cmd+J never opens an agent of the automations queue. Home follows only the
queue, so a turn of the automations queue never takes you off Home. The
sidebar's **Automations** section lists the automations queue under the queue,
with a waiting pill that counts its owed turns.

## Priority

Sometimes an agent matters more than the others, and you want to settle it
before anything else in your queue.

Move an agent to the front of the queue with Cmd+Shift+I (Ctrl+Alt+I on
Linux), "Mark priority" in the ••• menu on the agent's row, or "Mark as
priority" in the command palette. A ⚑ marks the agent in the sidebar. Priority turns come first, in the
order they opened. The flag stays until you clear it, across restarts, /clear,
handovers and crew harness switches. A snoozed agent stays snoozed when you
mark it.

## Queue v2

Experimental. In queue flow, an agent's asks and its turn are two things that
wait for you in two places. Queue v2 puts both in the queue. Turn it on in
**Settings → Experimental → Queue v2**.

- Each agent is in the queue once, as long as it owes a turn or has an open ask.
  Its place counts from the first of them.
- An ask whose agent is gone has its own place and opens in Asks.
- An agent opens on its oldest open ask, inside its tile. The tile's header has
  a track with each ask and, last, the agent's terminal or chat. Click a thing on
  the track to see it, or step with `]` and `[`. While you type in an answer,
  press Esc first. A second Esc shows the agent.
- Sending an answer, or dismissing an ask, brings the agent's next open ask, then
  the agent if it owes a turn or waits for an approval, then the next agent in
  the queue.
- An answer never settles an agent. **Settle** in the tile's header does, once
  the agent's open questions have answers. An answered ask stays on the track,
  checked, while the agent still waits for you.
- Each waiting agent appears in a tree under the agent that started it, all the
  way up its agent chain. The agents above appear even when they aren't waiting
  for you, without adding to the waiting count. On the computer, an agent that
  isn't waiting is a thin line that says its state, such as "closed". Click the
  line to open that agent. Several of them share one line when each is the only
  one under the one before it in the tree. The line names the agent nearest to
  the ones that wait, and "+3" means that it stands for three more. Click the
  line to open them in place, and click any of them to close them again. Waiting
  agents from the same chain come one after another in queue order. Click
  **Fold** above the list to show only waiting agents in that order, and
  **Expand** to bring the tree back. Your choice applies across the profile's
  windows and paired phones.
- The sidebar's full agent list has no default shortcut. Cmd+K (Ctrl+Shift+K on
  Linux) finds every agent by name, role, or the name of an agent above it, and
  shows the highlighted agent's chain. With the sidebar hidden, Cmd+K opens
  under the waiting count in the title bar. To keep a shortcut for the sidebar's
  full list, run "Customize keyboard shortcuts" from the palette and set one for
  "All agents".

On the phone, **Queue** shows the same tree and has no Asks section. The track
stands at the top of an ask, a chat and a terminal. The ✓ at the top right of a
chat or a terminal settles the agent. The asks of a snoozed agent are on its own
track, and not in the list.

The phone's tree has the same thin lines. Tap a line that ends in a state to open
that agent. Tap one that ends in a count, such as "+3", to open it in place, and
tap any of its lines to close it. An open line stays open until the app restarts.

Once you settle an agent on the phone, or your last answer finishes it, the phone
opens the next agent that waits, or the queue when none does. To go back to the
queue every time, open the app's **Pairings** tab and pick **Go back to the
queue** under **After you settle an agent**. The choice covers every pairing on
that phone. An agent that still has something for you keeps you with it either
way.

The asks button in the title bar still opens the list of all asks. It has no
number, because the queue counts them.

## Details

<details>
<summary>Why is an idle agent in my queue?</summary>

An agent is owed a turn as soon as its state becomes waiting, needs approval, idle or unknown, apart from the stops that [quiet notifications](#quiet-notifications) keep out. An idle agent has nothing left to do, so the next move is yours. An unknown agent may need you because Attn can't tell what it's doing. Becoming working, launching, scheduled or recoverable never opens a turn. An agent that Attn brings back after a reboot becomes idle at its prompt, so it is owed a turn even if you had settled it. Only you can tell whether it should continue. A Claude agent that compacts its conversation by itself while it sits at its prompt has said nothing new, so it opens no turn when the compaction ends.

An agent's run can start and end quickly, as when a run fails at once. Attn still counts that run: it opens a turn for the agent when the run ended in a state that owes one, and it delivers messages that waited in the agent's inbox.

By default, the attention supervisor (`attention_supervisor`, at the top of **Settings → Decision**) also opens a turn for an agent that stopped quietly but still needs you: it holds a result nothing else will bring you, or it waits on something that will never come. When the supervisor opens a turn, the agent's tile header gives the reason in a few words, such as "unread report", and its tooltip gives the full reason. The supervisor skips crew members. When its rules cannot decide on an agent, it sends what Attn knows about the agent and up to 4,000 characters from the end of its last message to a model. It tries the models in your home's routing list first, as [Using brout](using-brout.md) describes, and falls back to the agent's `standard` tier model (in **Settings → Models**) when the list is empty or none answers. To stop those calls and everything else the supervisor does, turn the switch off at the top of **Settings → Decision**.

Before it brings you an agent that something other than you can still move, the supervisor asks first, in the agent's attn inbox. An agent waiting on a background task gets a notice at 60 minutes and 4 hours into the wait, and at 20 minutes when the supervisor judges the wait stuck. The notice says which task it is and how long it has run, and asks the agent to check whether it can still finish, then keep waiting, fix the wait, or open its turn. Its turn opens when it makes no model request within 5 minutes of a notice, or keeps waiting after the 4-hour one. A delegate whose result goes to the agent that dispatched it doesn't come to you first: the supervisor asks that dispatcher to close the delegate, ask you, or leave it. A dispatcher that closed to wait on its seed counts too: the question goes to its seed and resumes it. When the dispatcher makes no model request within 5 minutes, the delegate's turn opens, or, when the supervisor found it finished, the delegate is marked finished as the next paragraph says. For a bot's worker, the supervisor then asks the bot instead, also when the dispatcher has closed. It never opens a worker's turn. With the setting off, the supervisor sends no notice and logs the one it would send.

When the supervisor finds any other agent finished, it first tells the agent in its inbox and asks it to close itself, or to say what is left. If no model request follows within 5 minutes, the agent shows "finished" on its tile and opens no turn. The mark ends at the agent's next model request, at a prompt you type, or at a later verdict other than finished. Settling a finished agent closes it, while settling any other agent only settles it. The supervisor's own judgment never closes an agent. It closes one by itself only when the agent is a delegate with nothing running whose stake is harvested or withered, and either its dispatcher still follows the stake or it is a bot's worker. When the supervisor closes an agent, a notice offers **Resume** for 10 seconds, and the notifications panel keeps an item that says why, such as "its seed fix-login was harvested", with its own **Resume**. The agent stays in the Sessions list like any closed agent. `attn state explain <agent>` prints the supervisor's latest verdict on an agent and its reason, whether or not Attn acted on it, and why no routing model gave an answer when the verdict fell back to the headless call.

An agent that an automation runs again on a schedule is not finished while the automation is enabled. The supervisor knows the automation and when its next run is due. Between runs, it opens the agent's turn only when the agent's last message asks you something or says what it left undone and needs your decision, not for a report of what it did. When an automation starts a new session for its runs, the old session gets no more runs. The supervisor finds it finished unless its last message asks or says that.
</details>

<details>
<summary>Why is a working agent still in my queue?</summary>

Prompting an agent doesn't settle its turn, so the turn stays owed while the agent works on what you asked. The turn ends when you settle or snooze the agent, when auto-settle settles it for you, or when the agent's session closes: you close it, or its terminal moves on to another conversation, as with /clear. Until then, the turn stays at the position it took when it opened, even if the agent stops and starts again. A session you resume owes no turn from before its close, and its next stop opens one by the usual rules.
</details>

<details>
<summary>Why didn't settling take me to the oldest agent?</summary>

Settling takes you to the agent after the one you settled, in queue order, and wraps to the top at the end. If you jumped into the middle of the queue, settling continues from there. Cmd+J (Ctrl+Shift+J on Linux) takes you back to the top. A priority turn at the top always comes first. When auto-settle or a snooze closes the turn on your screen, you move the same way. Settling another agent from its row keeps you where you are.
</details>

<details>
<summary>What stays out of the queue?</summary>

Shells are never owed a turn. Crew members stay in the Crew section until you turn on "Put the crew in the queue", a switch in Settings → Attention queue (search "crew") that the command palette also offers. A member that is owed a turn then waits in the queue too and keeps its pill. Turning it off, or running "Take the crew out of the queue", undoes that. The Chief keeps its own slot in the Crew section. The [Chief](chief.md#how-the-chief-differs-from-other-members) is a crew member and follows the same switch. Shared Codex sessions that keep running without a tile (hidden sessions) join the queue by default, and selecting one opens it in a terminal. Turn off **Show hidden sessions in the queue** (`queue_show_hidden_sessions`) in **Settings → Attention queue** to keep them out of the queue ([Hidden sessions in the queue](using-shared-codex.md#hidden-sessions-in-the-queue)). Runs of an automation whose `join_queue` is off, and the agents they delegate to, wait in [the automations queue](#the-automations-queue) instead. Every other run, and the agents it delegates to, waits in the queue like any agent.
</details>

<details>
<summary>Where are my agents that aren't waiting?</summary>

The sidebar lists as many waiting agents as fit, at least three, and a row below them counts the rest. Cmd+Shift+A (Ctrl+Alt+A on Linux) opens the full list, with a filter you can type into. The list shows the remaining waiting agents first, then the settled ones under Working, then the snoozed ones, with the snooze ending soonest on top. Cmd+Up and Cmd+Down (Ctrl+Shift+PageUp and Ctrl+Shift+PageDown on Linux) move you through that same order and wrap around at the ends. Cmd+Option+Up and Cmd+Option+Down (Ctrl+Shift+Up and Ctrl+Shift+Down on Linux) move you through the same order once you run out of tiles on the desktop.
</details>

<details>
<summary>When exactly does auto-settle settle a turn?</summary>

Auto-settle starts when an agent that is owed a turn goes back to work on a prompt you typed or annotations you sent. Work that starts from a message in the agent's inbox doesn't count. By default auto-settle waits through 30 seconds of work, then counts down for 15 seconds and settles the turn. You can set the wait from 5 to 3600 seconds and the countdown from 3 to 600, in **Settings → Attention queue**. Typing in the agent's terminal or moving the mouse over the terminal pauses auto-settle until you've been still for 5 seconds. Then the wait or countdown starts over. Auto-settle cancels as soon as the agent is no longer working.
</details>

<details>
<summary>How do I keep a turn that auto-settle is about to settle?</summary>

Press Cmd+. (Ctrl+Shift+. on Linux), or click "Settling…" in the tile header. The key stops every countdown on screen, and auto-settle leaves those agents alone until they next stop working. With no countdown showing, the key marks the agent you're looking at "Turn kept" instead, so the agent's current or next stretch of work won't settle the turn. Pressing the key again undoes that.
</details>

<details>
<summary>What happens on Home when nobody is waiting?</summary>

When settling leaves nobody waiting, Attn takes you to Home. Home shows "All settled" and a ticked box labeled "Take me to the next agent that needs you". While the box is ticked, Attn takes you to the next agent of the queue as soon as a turn opens, unless you go somewhere else first. If you go Home yourself with Cmd+Shift+H (Ctrl+Alt+H on Linux), the box stays unticked until you tick it.
</details>

<details>
<summary>What happens when a snoozed agent finishes or asks for approval?</summary>

The agent stays snoozed, and it has no turn until the snooze ends. If the agent is then waiting, needs approval, is idle or is unknown, it gets a turn dated to when the snooze ended, so the turn comes after turns that opened earlier. If the agent is still working, it goes back under Working and is owed a turn the next time it waits for you.
</details>

<details>
<summary>Can the Chief or my agents snooze or prioritize agents for me?</summary>

Yes. Ask the Chief or an agent, or run `attn session snooze <id> --until <when>` yourself. `<when>` is a duration such as `2h`, one of `tomorrow`, `saturday` or `monday` (9:00 unless you add a time, as in `"tomorrow 14:00"`), or an exact RFC 3339 time. An agent can snooze itself and the agents below it in its agent chain. The Chief can snooze any agent in the Chief's profile. From a terminal outside Attn, you can snooze any agent. `attn session unsnooze <id>` follows the same rules. `attn session priority on|off --session <id>` sets or clears the flag on any agent. Without `--session`, the command acts on the agent running it. Snoozing settles the agent's turn until the snooze ends. Unsnoozing and changing priority settle nothing. An agent can put itself in your queue with `attn turn open` and take itself out with `attn turn settle`, but only for a turn it opened that way. A turn that opened when the agent stopped is yours to settle.
</details>

<details>
<summary>Do turns and snoozes survive a restart?</summary>

Yes. Attn keeps owed turns and snoozes in its database, so restarting the app, the daemon or your machine doesn't settle a turn or lose a snooze. A snooze that ran out while the daemon was stopped ends as soon as the daemon starts again. A daemon restart does drop a running auto-settle countdown, and that turn stays owed until you settle it. A turn that holds the reply to a Quick Capture keeps that standing, so notifications after the restart still leave it in your queue. Only a restart before the agent finishes that reply, including while the reply waits for the agent's current task to end, loses it, and the next notification can then take that agent out of the queue like any other.
</details>

<details>
<summary>Does the queue cover all my profiles?</summary>

Each profile has its own queue, and it holds only that profile's agents. Turning the queue on or off applies to every profile at once, and so do auto-settle and the crew switch.
</details>

## Quiet notifications

Attn notifies agents all day: a delegate's message, a seed update, a pull request
update, the answer to an ask. Those notifications don't send you to agents that do
not need you. In queue flow:

- An agent whose run a notification started stays out of your queue when it stops, unless it
  needs an approval, Claude Code reports that its run failed, such as on a usage
  limit, or Attn can't tell what it's doing.
- An agent waiting for you leaves the queue when a notification sets it working
  again, unless it is waiting on the reply to a message you sent (below). If the
  agent is on screen, you stay there, and settle moves you on as usual.
- An agent that needs you runs `attn turn open`. That command puts the agent in
  your queue when the agent stops. Notifications do not take the agent out. You
  settle the agent, or the agent runs `attn turn settle`.

A message you send through [Quick Capture](quick-capture.md) or `attn send` is not a notification.
Its run is yours, and the agent goes into your queue when it stops, so you see
the reply. The same happens if you type into an agent or send it such a message
while it works on a notification. Notifications that reach the agent after that
reply leave it where it is in your queue until you settle it.

Quiet notifications are on by default. To have every notification run open a
turn when it stops, turn off **Settings → Attention queue → Quiet notifications
in the queue**. That setting changes only the queue: the
[phone](phone-app.md#notifications) stays silent for those stops either way,
unless the run failed.

## Sounds

The desktop app can play a short sound when an agent needs you, or when a
delegated agent or a run in [the automations queue](#the-automations-queue)
finishes. Sounds are off by default. Turn on **Desktop audio** in **Settings →
Attention queue → Sounds**. The switch applies across profiles, in both queue
flow and desktop flow.

For each event, choose **Always**, **When focused**, **When unfocused**, or
**Off**, and use **Test** to hear the sound:

| Event | Plays when | Default |
|---|---|---|
| **Needs approval** | An agent stops for permission | Always |
| **Errors** | An agent hits an error, Attn cannot tell what an agent is doing, a launch fails, or a critical alert arrives | Always |
| **Asks** | An agent opens an ask | When unfocused |
| **Owed turns** | An agent outside the automations queue owes you a turn in queue flow, or waits for you in desktop flow | When unfocused |
| **Delegations and automations** | A delegated agent or a run in the automations queue finishes or closes | Off |

**Sound pack** offers **Subtle**, **Crisp**, and **System**, with **Subtle** as
the default. **System** plays macOS alert sounds on a Mac, or **Subtle** on
Linux. **Volume** runs from 0% to 100%, at 70% by default.

On a Mac, nothing plays while the screen is locked. Starting Attn, reconnecting
to the home, or switching profiles plays nothing for what was already waiting.

On Linux, Attn plays sounds with PipeWire's `pw-play` or PulseAudio's `paplay`.
Without either in `PATH`, nothing plays, including **Test**, and the **Sounds**
section says so. Attn checks again each time you open **Settings → Attention
queue**.
