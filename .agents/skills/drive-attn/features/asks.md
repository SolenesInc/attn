# Asks

An ask lets an agent put a question to the user and keep working. The user answers asks from all agents in one asks view, whenever it suits them, without opening the agents' terminals. The answer reaches the agent as the user's message. An agent can also tell the user something that needs no answer, and the user dismisses it with one press. An ask is markdown with one or more question blocks, and something told is markdown with none. Both can hold tables, diagrams, pictures, links, and commands to run.

- **People:**
  - `dock.asks` opens and closes the asks view, as do "Open asks" in the palette and the asks button in the title bar. The asks view opens on the ask of the agent on screen. If that agent has none, the asks view opens on the ask it showed last, or else on the first ask.
  - An agent with an open ask carries a mark on its sidebar row and on its crew pill, shows a chip on its tile, and offers "Answer ask" on its agent card. Pressing the mark, the chip, or "Answer ask" opens the agent's oldest ask. The agent's off-screen entry on the shelf and its desktop's chip, on the collapsed sidebar or in attention queue flow, also carry a mark, but pressing them goes to the agent or the desktop instead.
  - The chip on a bot's chat also stands for the asks of the bot's workers and routines. For any of these asks, pressing the mark, the chip, or an "Answer" button opens the bot's chat at the question's card instead of the asks view ([bots.md](bots.md)). The asks view lists these asks too.
  - Home lists the open asks ([home.md](home.md)).
  - In the asks view, the user answers the questions, attaches files, adds a note, and sends. Pressing `?` lists the keys of the asks view. After an answer, the asks view moves to the next ask.
  - The list in the asks view groups asks by the agent that gets the answer. Asks whose agent has an open attention turn come first, the longest open turn first, and the asks of snoozed agents sit under "Snoozed".
  - An answered or dismissed ask stays in the asks view for a day, behind "Replied". The user can send a follow-up on that ask.
  - A tile in its own window has no asks view. Pressing its ask chip opens the asks view in the main window and brings the main window forward.
  - The user can also answer asks from the phone ([phones.md](phones.md)).
  - "Asks" in **Settings → Agents and models** (`asks_enabled`, on by default) turns asks on and off. The same section holds the setting for how the asks button in the title bar moves while asks are open.
- **Agents:** agents run `attn ask` for a question and `attn tell` for something that needs no answer, and `attn ask list`, `show`, `amend`, and `close` for what they sent, or call the tools `ask`, `tell`, `ask_list`, `ask_show`, `ask_amend`, and `ask_close`. `attn seed show` lists the open asks about a seed. `attn agent attachment` saves a file that came with an answer or from a command. `attn skill --reference ask` tells agents when to ask and what an ask should show.
- **Triggers:** a job that runs once a minute checks for any question whose `Default:` time has passed and tells the agent to go ahead with the default choice. The ask stays open, and a later answer still reaches the agent.

## Who gets the answer

- **An ask about a seed:** the answer goes to whichever agent tends the seed when the user sends the answer, and attn keeps the answer on the seed as a note. If another agent tends the seed later, that new tender holds the ask from then on: `attn ask show` names the new tender as the asker, and the agent that opened the ask can no longer read, amend, or withdraw the ask.
- **An ask without `--seed`:** if a delegate asks without `--seed`, the ask is about its delegated seed while the delegate tends that seed. Any other ask without `--seed` belongs to the asking session, and closing that session withdraws the ask. A crew member's ask belongs to the crew member instead, and stays when the session closes.
- **When no live agent tends the seed:** an ask about a seed stays open when the agent that tends the seed closes, and if an agent waits on the seed, the answer resumes that agent. Otherwise, and also when attn cannot resume the agent or `garden.tender_resume` is `off`, the asks view says "No agent will get this answer" or why the answer waits. The user can then send the answer to the chief if the profile has one, which starts a session for a chief that has none.
- **A follow-up:** a follow-up follows the same rules as an answer. If nobody tends the seed and the profile has no chief, the follow-up waits for the next agent that tends the seed.
- **Overseers:** an agent can read, amend, and withdraw the asks of the agents below it in its agent chain, and the chief can do the same for every ask in its profile. The answer still goes to the agent that holds the ask.
- **Bot chats:** the chats of one bot can read each other's asks, but cannot change them.

## The panel beside a question

A link in an ask opens as a tab in a panel beside the question, so a half-written answer stays in view (`ask-panel`). Seeds, markdown files, text and code files, module screens, surfaces, artifacts (macOS), and commands open in this panel. Other files open as [markdown.md](markdown.md) describes.

- Pressing "Move to desktop" turns the open tab into a tile, along with any text that is not saved yet. Moving a command's terminal leaves the asks view open, while moving any other tab closes the asks view and goes to the tile.
- Pressing "Run" on a command starts the command at once, in the folder and on the machine that the block names. While that shell is open, pressing "Run" again shows the open shell. Once that shell has ended, pressing "Run" starts the command again. Closing the command's tab ends its shell.
- Selecting a terminal's tab, by a press or with the keys that change tabs, gives that terminal the keyboard. A terminal that opens by itself does not take the keyboard from an answer the user is typing.
- When a command ends, the agent hears how the command ended without the user sending anything. The command block specifies whether the last lines or a file go along with that report, and the text beside "Run" says so before the user presses "Run". attn hides secrets in the last lines.
- While a command runs, "Send" reads "Send and stop". Sending the answer ends that command's shell, unless the user moved the shell to the desktop.

## Differs

- **Setting:** an agent keeps the asks setting it started with, so turning asks on does not let an already running agent ask. The shortcut, the palette command, and the title bar button are available while asks are on or while any ask exists.
- **What an open question blocks:** an agent cannot harvest, park, or replant a seed that has an open question. While an agent holds an open question, about any seed or none, it cannot run a `seed wait` that would close it unless it passes `--stay`, and it cannot close itself when that would leave an ask with no agent to take the answer. Something told does not block a harvest and stays open after one, but something told that names no seed keeps its session open in the same way. The user can harvest a seed at any time, which withdraws the seed's open questions. A wither by anyone withdraws the seed's questions and what was told about it.
- **Attention queue:** an answer hands the attention turn back to the agent, unless the agent needs approval. A dismissal settles the agent's attention turn, unless another of the agent's asks is open or the agent needs approval.
- **Restart:** asks, answers, and half-written answers with their files survive restarts of the app and the daemon. A half-written follow-up does not. A command running when the daemon restarts keeps running, but attn reports that it did not see the command end.
- **Several windows:** a half-written answer appears in every window and app connected to the same daemon, but not on the phone.
- **Pictures:** attn copies the pictures of an ask when the ask opens, so the agent can delete its own files. An animation shows only its first frame in the asks view and plays in the gallery.
- **Limits:** an ask holds at most 12 questions, 64 KiB of markdown including its amendments, and 5 MiB of pictures.
- **Outposts:** an agent on an outpost asks in the same way, and the home keeps the ask and its pictures. A link opens the file on the machine that the link names, and a command runs on the machine that its block names.
- **macOS and Linux:** on macOS, a web link or an artifact link opens in a panel tab, and ⌘-click opens the link in the browser. On Linux, both always open in the browser. Recordings open in the panel only on macOS.
- **Idle cost:** an open asks view repaints nothing while the user does nothing. With `asks_button_motion` set to `remind` (the default), the asks button moves again every `asks_button_remind_seconds` while the asks view is closed and an ask that is not snoozed is open.

## Traps

- The letter and number keys in the asks view work only while keyboard focus is outside a text field. An ask opens at its top, with focus in the first question if all of its first control is in view, and in the ask's text otherwise. Press `asks.subject` before you use a letter key. Pressing the middle of an ask part can land on a picture and open the gallery.
- While a command's terminal in the panel has keyboard focus, letters and `Escape` go to its shell. Press `dock.asks` to return to the question.
- After the asks view closes, letter keys go to whatever holds keyboard focus, such as an agent's terminal.
- Sending an answer does not confirm delivery. The asks view moves on as soon as the daemon has the answer, so read the agent's screen to confirm that the answer arrived.
- A mock Claude gets an answer at once. An agent that attn types into gets the answer only after its terminal has been quiet for 30 seconds, and `wsctl input` restarts that wait.
- An answer arrives as one prompt holding the user's words. In a mock agent fixture, put a turn that matches `🙋` first, or another turn may match those words.
- While the asks view is open, the accessibility tree keeps the old count on `titlebar.asks`, even though the screen shows the new count. Close the asks view before you read the count.
- A link in an ask is keyed by its destination, such as `plan.md` or `attn://surface/<id>`. A seed named in the text is keyed `attn-seed:<id>`, and an agent named in the text is keyed `attn-session:<id>`. When a link wraps onto a second line, `bridge press` can miss the link, so press the link with `"at": [0.97, 0.25]` instead.
- `bridge key` with `mod+v` pastes nothing. Use `bridge paste` or `bridge drop`.
- "Attach file" opens the operating system's file dialog, which `bridge` cannot reach. Drop the file on `asks.sheet`, or on `asks.q.<key>.drop` for a question that asks for a file.
- `wsctl rm-session` does not close a chief session that an answer started. Run `attn handoff --session <id>` with a letter instead.

## By hand

- **An ask from an outpost:** pair an outpost ([outposts.md](outposts.md)). Have an agent on that outpost send an ask with a picture, a link to a file on the outpost, a link to a file at the home, and a command on the outpost. The asks view shows the picture, each link opens its own file in a tab, the tab of the outpost's file names the outpost, and the command writes its file on the outpost.
- **A web page or a recording in the panel:** on macOS, press a web link and an MP4 link in an ask. Each link opens in a panel tab beside the question, and the browser's reload and zoom shortcuts act on the web page. Because `bridge shot` omits the web page, capture the screen instead.
- **One draft in two windows:** have a module screen show an ask ([modules.md](modules.md)), and move that tile to its own window. Words typed in one window appear in the other within a second, and the cursor stays where it was. Because `bridge` reaches only the main window, type into the other window as [desktops.md](desktops.md) describes.
- **A pinch in the gallery:** on a trackpad, show two pictures side by side and pinch over one picture. Both pictures zoom together.
