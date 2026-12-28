# Vents

Vents let an agent file a short report about what got in its way, such as an `attn` command that failed, instructions that contradict each other, or a capability the agent had to work around. Nobody replies, and the agent keeps working. Later, the user reads the vents like bug reports, and can plant a seed from one, dismiss it, or send it to attn's maintainers.

- **People:**
  - `ui.openSettings` opens Settings, and `settings.nav.analytics` opens **Settings → Analytics**, where the Vents list shows new vents above done vents.
  - The panel beside the list shows the selected vent: its text, when it was filed, the agent and its model, the stake seed, attn's build, the experimental settings, and whether the vent stays on this machine.
  - With the vent actions, you can open the agent, its transcript, or its stake seed. You can also plant a seed, dismiss the vent, file it under attn or tools, send it, and undo. Each action has a key listed at the bottom of the page, where `x` appears only while sharing is on, and most actions have a button in the panel.
  - In Machine settings on the same page, you can turn "Tool vents" and "Send vents" on and off. "Send vents" shows only while sharing or that setting is on. In a shell, `attn settings set` does the same with `analytics.tool_vents` and `analytics.share_vents`. The other settings on that page are in [telemetry.md](telemetry.md).
- **Agents:**
  - `attn vent` files a vent, and `attn vent withdraw` takes back a vent that the same session filed. In attn's tools, those commands are the functions `vent` and `vent_withdraw`. `attn_record` runs `vent`, while `vent_withdraw` needs `attn_do`.
  - An agent that is offered attn's tools reads one line about `vent` at launch and reads the rules with `skill({command: "vent"})`. An agent without attn's tools reads the rules in its launch instructions if usage analytics was on when the agent launched.
  - Outside the attn repository, the `a-reflect` skill proposes one vent for its findings about the skills that attn installs, and files the vent after the user approves. Inside the repository, the skill proposes a change to their source instead.
- **Triggers:**
  - An hourly job deletes a vent 30 days after the user dismissed it or its agent withdrew it. The job never deletes a vent that was neither dismissed nor withdrawn.
  - While sharing and `analytics.share_vents` are both on, attn queues each new attn vent for upload.
  - While sharing is on, attn uploads queued vents with its other records every 5 minutes. attn also uploads them at once when sharing turns on.

## Differs

- **Settings:** a vent needs `analytics.enabled` to be on at two moments: when the agent launched and when it files the vent. A tool vent also needs `analytics.tool_vents` to be on at both moments. If the user turns either setting off while an agent runs, attn refuses vents that the agent's launch instructions still allow.
- **Harnesses:** in attn's tools, the launch line about `vent` does not depend on usage analytics. While usage analytics is off, an agent with attn's tools still reads that it can vent, and attn refuses its vent.
- **Limit of one vent a turn:** attn's messages say "turn", but the limit counts agent runs. A queued message that starts another turn in the same run does not allow a second vent. A daemon restart starts a new count.
- **Order:** new vents appear newest first. Done vents sort by when they were dismissed, withdrawn, or planted, with the latest first.
- **Planting:** when the user plants a seed from a vent, the seed's title is the first line of the vent, cut at about 100 characters. The seed's body holds the whole vent and where the vent came from. The user can plant only one seed at a time from a vent, and cannot plant a seed from a withdrawn vent.
- **Undo:** undo reverses only the last action, and only until the user leaves the page.
- **Sending:** pressing send only queues a vent for the next upload. While sharing is off, a queued vent leaves the queue once it is 7 days old. The user can take a vent out of the queue, but only undo can put a vent back. After the upload, the vent stays marked as sent and stays filed under attn. A withdrawal does not take back the copy that was sent.
- **What leaves the machine:** a sent vent carries its text, the harness and its version, the models, the turn, the time, the build, and the experimental settings. It leaves out the agent's name, stake seed, and transcript. A tool vent is never sent unless the user first files it under attn.
- **Profiles:** a vent belongs to its agent's profile. "Clear the local record" deletes the dismissed vents of the current profile only, although it deletes the analytics records of all profiles.
- **Outposts:** the home records the vents of an agent on an outpost, so those vents appear in the home's app. The agent cannot vent while the outpost cannot reach the home.

## Traps

- Known fault: until you select a row, the page acts on the top vent. When a new vent arrives, it becomes the top vent, so the next key acts on the new vent instead of the vent you were reading. Press a row before you press a key.
- Known fault: "Clear the local record" also takes every queued vent out of the queue, so those vents are not sent. If no dismissed vent is deleted at the same time, the page keeps saying "Sending with the next batch" until the list next changes or the app restarts.
- After you dismiss a vent or plant a seed from it, the selection moves to the next new vent below, if there is one, so a second press of the same key acts on another vent. Use undo to take either action back. You can also restore a dismissed vent later from its row, but a planted vent offers no restore.
- A row's key, such as `item0`, is its position in the list, so a vent's key changes when a vent arrives or is dismissed. Find a row by the text in its name.
- A withdrawn vent has no action buttons, but some keys still work on it: the keys that open its agent, transcript, or stake seed, and, unless the vent was sent, the key that files it under another kind.
- Turn on usage analytics before you launch the agent that will vent. If you turn usage analytics on later, an agent that is already running still cannot vent.
- `--session` lets a shell vent as any live agent. Use `--session` only for setup, because a vent filed this way uses up that agent's vent for the agent run and does not prove that the agent can vent.
- If you turn usage analytics off, the Analytics section and its vents stay. The page is dimmed until usage analytics is on again.
- A named instance uploads to `http://127.0.0.1:1`, where nothing listens. While sharing is on, a queued vent in a named instance stays "Sending with the next batch", and the page shows why. To see a vent sent, start the daemon with `ATTN_ANALYTICS_INGEST_URL` set to a local stand-in, as the last check does. Never set `ATTN_ANALYTICS_INGEST_URL` to the address of the real service.

## By hand

- **An agent on an outpost:** this check needs a second machine enrolled as an outpost ([outposts.md](outposts.md)). Launch an agent on the outpost while usage analytics is on, and have the agent run `attn vent`. The vent appears in **Settings → Analytics** on the home, under the agent's name.
- **An agent that decides to vent:** this check needs a real harness that is signed in, because the mock agent runs only what its file says. Give the agent a task with an `attn` command that fails, and check that the agent files one vent and goes on with the task.
- **A vent from `a-reflect`:** this check also needs a real agent in a conversation where a skill that attn installs misled the agent. Run the skill and approve its proposal. The vent appears in the list only after you approve.
- **Deleting old vents:** this check needs an instance that has held a dismissed vent for 30 days. Within an hour after those 30 days pass, the vent is gone from the Done group.
