# Crew

Crew members are permanent, named agents that keep what they know across sessions without keeping a conversation. Each member has a charter, which says who the member is, and a member home folder, which holds the charter and the letters. A member works in one session at a time, ends the session by filing a letter, and starts its next session from that letter. Every profile has one member from the start, the Chief, who looks after your other agents. The guide describes [members](../../../../docs/guide/reference/crew.md) and [the Chief](../../../../docs/guide/reference/chief.md) from the user's side.

- **People:**
  - **The sidebar's Crew section** shows each member as a pill, with the Chief first. Pressing a member between sessions twice starts a session for that member, while a Chief that has a harness starts with one press. Each pill's menu opens Manage crew on that member, and the menu for a member in session also lets you ask the member to close.
  - **Manage crew** opens from the palette and from "manage" in the Crew section. It holds the roster along with each member's charter, letters, seeds, and launch settings for the next session.
  - **The Chief:** pressing a Chief that has no harness opens its setup, which also opens automatically in a new, empty profile. From the palette, you can set up, start, and ask the Chief to close.
  - **A seed's page** has "Send to Chief", which makes the Chief the seed's tender so that the Chief decides how the work goes on ([garden.md](garden.md)).
  - **Settings → Attention queue** and the palette let you put the crew in the attention queue ([queue-flow.md](queue-flow.md)).
  - The phone app shows the crew and lets you start a member ([phones.md](phones.md)).
  - In their own shell, people run the same commands as agents, except for `attn crew prime`.
- **Agents:** any agent can run `attn crew` to list, create, configure, start, and close members, and can message a member by name with `attn agent msg`. A member files its letter with `attn handoff` and reads its orientation again with `attn crew prime`, while the Chief runs `attn onboarding`. The tools `crew_<verb>`, `handoff`, and `onboarding` do the same ([agent-tools.md](agent-tools.md)). `attn skill --reference charter` tells a member how to write its charter.
- **Triggers:** when an item arrives for a member between sessions, attn starts a session for that member. The item can be a message, an update about a seed that the member tends, an answer to one of the member's asks, or an automation run that messages the member ([automations.md](automations.md)).

## Differs

- **Who may close a member:** only the member itself can close its session. Closing from the app, the palette, or `attn crew close` sends a request, and the session continues until the member files its letter. Both `attn agent close` and the app refuse to close a member's session outright.
- **Who may change a running member:** only the member itself, the agents above it in the delegation chain, the Chief, and you may change a running member. attn refuses `attn crew apply` and `attn agent reload` from any other agent.
- **Applying saved settings:** when the harness and session kind stay the same, applying reloads the session in place and keeps its conversation. When switching to another harness, or between a terminal and a chat, attn asks the member for a letter, and once the member files that letter, the next session starts at once from it. Saving the old harness again, or asking the member to close, cancels the switch.
- **Default model:** a member in a terminal without a saved model runs on `default_terminal_model_<harness>`, or on the harness's own default model when that setting is empty. A member in a chat without a saved model runs on the harness's own default model. The model picker marks that model. Picking the marked row saves that model's exact id, so the member stays on that model when the default changes. Running `attn crew set <member> --model ""` returns the member to the crew default. A reload also applies the member's model: a member without a saved model moves to the default of that moment.
- **Resuming a closed session:** resuming a member's closed session makes that session the member again. attn refuses to resume a closed session while another session is the member, or when the member is retired.
- **Names and keys:** a member's name is unique in its profile regardless of case. A member also answers to `member:<key>`, which never changes, and the Chief always answers to `chief`. To a command, a member in another profile does not exist.
- **Member homes:** attn places each new member home inside the profile's Notebook. Renaming a member also renames that folder, though if the member is in session the folder rename waits until the next session. A member home outside the Notebook stays where it is until you run `attn crew move-home`. If the Notebook folder changes, every member home also stays where it is until you run `attn crew move-home`.
- **Restart:** the charter and the letters are stored as files. The roster, the launch settings, the link between a member and its session, and unread mail all survive a restart of the daemon.
- **Outposts:** crew members run only on the home's machine.
- **Harnesses:** a member can run on any harness that takes a first prompt. attn turns off the harness's own memory for member sessions, so that only the charter, the letters, and the seeds carry over.
- **Flow:** both flows show the same Crew section. In desktop flow, a member's own unnumbered desktop is left out of the desktop list when it holds nothing else. `queue_crew_enabled` controls whether a member that is owed an attention turn waits in the attention queue, and this setting applies to every profile.

## Traps

- A retired member still holds its name, and nothing deletes a member. Use a new name in each run, or restore the old member with `attn crew restore`.
- A new member works in its member home, so a mock agent finds its fixture only after you run `attn crew set --cwd` to point the member at the folder that holds the fixture.
- Each start, harness switch, and `/clear` gives a member a new session id. Read the new session id from `attn crew list --json` after each one.
- `attn handoff` closes the session that runs it, so an agent's reply to that command never shows. Run `attn handoff` from your shell with `--session` instead, and pass `--json` to read the letter's path.
- Mail that a member did not read before filing its letter starts the member's next session within seconds, even though `attn handoff` prints that attn started no session. Let the member read its inbox first when the member must stay between sessions.
- `wsctl rm-session` does not close a member's session. Only filing a letter does, so a check must close each member session it starts.
- A ring waits until the session can take input, and typing with `wsctl input` holds rings back for 30 seconds. Because the close request, the harness switch, and the reload notice all arrive as rings, wait for their text in the terminal.
- A folder that you create under `crew/` in the instance's data folder becomes a member only when the daemon starts. `attn crew create` needs no restart.
- Retiring a member while it is in session does not end the session. The session runs until the member files its letter, and `attn crew start` still returns that session, but attn refuses messages sent to the member's name and the session cannot claim a seed.
- While Manage crew is open, the sidebar and the title bar ignore presses.
- Pressing "Start" in Manage crew closes Manage crew and switches to the new session.
- "Find a member" appears only when the profile has more than five members.
- On a named instance, the Chief is a real member whose harness is `claude` once you set it. The mock agent stands in for the Chief, but does nothing without a fixture. Point the Chief's working folder at a folder with a fixture before you start the Chief, and clear that folder afterwards with `attn crew set chief --cwd ""`.

## By hand

- **The Chief's onboarding conversation:** this check needs a real agent because the mock agent cannot hold a conversation. On a fresh instance, set up the Chief and start it. The Chief greets you, asks whether to go through onboarding, and leads you through the steps one at a time. After the last step, the Chief runs `attn onboarding done`, and `attn onboarding` says that no onboarding is pending. A profile that had sessions before its Chief gets the tour instead of the full path.
- **The Notebook folder in the Chief's setup:** the folder button opens the system folder dialog, which `bridge` cannot reach. Choose another folder in the macOS VM ([macos-vm.md](../../../../docs/internal/macos-vm.md)) and start the Chief. `attn crew list` shows the Chief's home in that folder, and `attn settings get notebook.root.effective` for the new profile prints that folder.
- **"Choose SVG…"** in Manage crew opens the system file dialog, which `bridge` cannot reach. Pick a drawing in the macOS VM, and the member's pill, Manage crew, and the phone show that drawing. The checks set a drawing with `attn crew set --icon-svg`.
- **No harness for the Chief:** this check needs a machine without Claude Code or Codex. The Chief's setup says that no harness on the machine can run the Chief, and pressing "Check again" finds a harness that you install while the setup is open.
- **An upgrade from a session that was the Chief:** this check needs a copy of a database from before the Chief became a crew member. The first start fills in the Chief's harness, model, effort, and folder from that session, and the Chief's greeting names that session.
- **A member in a chat:** this check needs a harness that is signed in for chats ([harnesses.md](harnesses.md)). Start a member with `--chat`. Its session opens as a chat, and applying a change between chat and terminal asks the member for a letter.
