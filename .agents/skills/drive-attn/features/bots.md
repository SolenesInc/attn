# Bots

A bot is a permanent agent you can message at any time. Each bot has its own instructions, one bot chat, a bot folder in the Notebook, skills (recipes for recurring tasks), a memory of what the user told it, and routines (prompts it runs on a schedule or once at a set time). A bot can start other agents as workers and answer their questions before you have to. Bots are experimental and need `bots_enabled`, `chat_agents_enabled`, and `modules_enabled`. When any of the three is off, the sidebar has no Bots section and `attn bot` names the setting that is off.

- **People:**
  - The sidebar's Bots section has one row for each bot and a button to create a new bot. Each row shows the first line of the last message and marks the bot's status: dots over the picture while the bot itself is busy, a glow around the picture while a worker or routine works for it, a number for unread messages, a "?" while a question waits, and a dot in the failed color after a failure.
  - The bot chat shows the user's messages, what the bot sends with `say`, and cards, and no other work. When a turn ends with no `say`, emoji, or card from the bot, the chat shows the last thing the bot wrote. Cards show questions, workers for one request, messages with another bot, failed runs, and changes to the bot's instructions, skills, memory, or routines.
  - The bot chat names no harness, model or permission mode. What opens their menus in other chats opens the bot page's Profile tab, and `/` lists no `/model` or `/effort`.
  - While the bot works on a user message, three dots (`tile.<pane>.chat.reply_dots`) appear below the bot's last words. The bot can also answer with an emoji alone, on the user's message or the card the user just answered.
  - The bot chat header's picture has the same busy dots and glow as the picture in its sidebar row, and the name of `tile.<pane>.state` states that status in words. The header also names the oldest open question and counts any others. Pressing that question jumps to its card.
  - The details button in the bot chat header opens the bot page beside the chat, with Profile, Instructions, Memory, Skills, Routines, and Workers tabs. The bot page opens on Workers while a worker is busy.
  - The title bar, the preview box below a title-bar name, the desktop overview, and the palette's agent list show the bot's picture with its row's status marks. In the first three, an approval or failure is a small dot on the picture, and a word in the palette.
  - A paired phone shows bots too ([phones.md](phones.md)).
  - In their own shell, people run `attn bot` and `attn routine`, passing `--bot` to each command about a skill or a routine.
- **Agents:**
  - A bot changes itself and its routines with `bot_*` and `routine_*` functions, without naming which bot it means.
  - A bot creates, changes, and removes skills by writing files in `skills/<name>/` in its bot folder. `bot_skill_ls` lists skills and names folders attn cannot read as a skill, and `bot_skill_revert` reverts a skill folder to its previous state.
  - Five tools exist only for bots: `say`, `react`, and `bot_msg` in the bot chat, plus `ask_answer` and `ask_pass` in both the bot chat and its routine chats. attn refuses `react` in a turn with no user message.
  - Information a bot needs without the user having written it, such as a worker's question or a change to its instructions, reaches the bot as an `<attn-note>` at the start of its next prompt. The bot chat does not show that note, and `turn_hide` keeps the bot's own words about such a note out of the chat too.
  - Every chat of a bot starts with its list of skills, and changes to that list reach the bot as a note.
- **Triggers:**
  - The daemon checks for due routines once a minute, so a run starts up to a minute after its scheduled time.
  - A worker's question goes to the chat that started the worker. If the bot passes the question on, ends its turn without answering, or cannot start, attn asks the user.
  - attn closes a worker 15 minutes after the bot reads its result.

## Differs

- **Opening a bot question (`bot-question-press`):** pressing a question from a bot, its worker, or its routine opens the bot chat at that question's card, including from Home, from another agent's marker, or from a module. Only the Asks button, its shortcut, and the palette open the asks view, which lists the same questions. If the bot chat has no card for a question, pressing that question opens the asks view.
- **Routines and the bot chat:** each routine runs in its own routine chat. A run reads up to the newest 40 messages from the bot chat since the previous run, and the bot chat hears about the run only through `routine_report` or when the run fails. A routine worker's question goes to the routine first, then to the bot, and then to the user. The answer to a question that the routine itself asks goes to the routine, and the bot does not hear about it.
- **Routine runs and skipped times:** a routine run continues until its routine chat is done and every worker it started has finished its seed or waits for a date or a message. Scheduled times arriving before then are skipped, and `attn routine run` is refused. The bot page and `attn routine show` count skipped times on one line, while `attn routine ls` omits them.
- **Missed times:** if attn was not running at a routine's scheduled time, the routine runs once after attn starts. A routine with `--catch-up skip` runs only when less than five minutes late.
- **Removed routines:** a removed routine's chat and runs are removed 14 days after the routine was removed or after its newest run, whichever is later.
- **Time zone:** a routine follows the home's clock unless it has its own time zone, which then shows after its schedule.
- **Failed routine runs:** a routine run that ends with an error adds a line with **Open run** to the bot chat and counts as an unread message. A run whose agent did not start adds a line that unfolds to the error and **Run now**, and the bot's row shows "?" until an agent of the bot starts.
- **Bot chat start failures:** if the bot chat's own agent does not start, the bot's row shows the failure dot instead of "?", and the chat shows the card "Agent did not start" with **Details**. Closing the card with its × or with Escape leaves a line that opens to the error and clears the failure dot from the row. attn tries to start the agent again only when the next message arrives.
- **Emoji replies:** a turn in which the bot sends only an emoji does not count as a new message, so the unread count, the row's last-message line, and phone notifications ignore it.
- **Workers of a request:** one mark on the worker line in the bot chat stands for all workers of a request. The mark animates while any worker works, is "?" when a worker needs the user and none works, and is a grey dot when the remaining workers wait for a date or for the bot. Once all workers finish, the mark is a tick, or a red cross if any failed. A worker that needs the user keeps its row below the line even while the line is collapsed. The line shrinks once all workers finish and the user has read what the bot wrote about the last result.
- **Messages between bots:** both bot chats show one line for messages that belong together, summarizing what came last from that chat's point of view. Pressing the line expands every message in place, and animated dots appear while the bot that was asked is working. Because the line is not a message from the bot, the unread count, the row's last-message line, and phone notifications ignore it. Questions sent to several bots in one turn share one line in the asking bot's chat. While the other bot has an open question for the user, the line shows that question and a "?" that leads to it.
- **Changes:** a bot gets a note when someone else makes a change, and none for its own changes. Only the newest change to the description, the instructions, a skill, or a routine has **Revert**. attn keeps the newest 10 versions of the description and of the instructions, and an older change's card shows only its title.
- **Skills:** attn also keeps the newest 10 versions of each skill, with the whole folder for each. A change the bot makes in a turn appears as a card when the turn ends, while a change anyone else makes in the folder appears after its files go unchanged for a minute. If the folder changes after a form on the bot page opens, attn refuses to save the form. Cancel the form and open it again.
- **Memory:** a bot's memory is a list of numbered facts. The bot can save a fact only with words that the user wrote in a message or an answer, and only the bot and the user on the bot page change facts. attn keeps every version of a fact. Each chat of the bot gets all facts at its start and after a compaction. When they are longer than `NOTE_CHARS`, it gets those that changed last and finds the others with `bot_memory_search`. For bots and crew members, Claude Code and Codex in a terminal keep no notes of their own.
- **Lists of agents:** a bot's workers and routine chats never appear in the sidebar, the attention queue, or the palette. They appear in the sessions list, where **Focus** opens one and **Close session** ends it. A routine chat closes only once its routine is removed, the chat is idle, and its workers are closed. Closing a worker's tile only removes that tile from the desktop.
- **Closing a worker:** when the user closes a worker before its seed finishes, attn tells the chat that started the worker. When an agent closes the worker, attn tells nobody.
- **Earlier messages:** a bot chat and a routine chat only continue from the end, so neither has **Edit** or branches. A worker that runs as a chat has both.
- **Harnesses:** a routine chat uses the harness, model, and effort the bot chat has when the run starts. A Claude Code bot picks up changed instructions as its new system prompt on its next message.
- **Closing a bot chat:** attn refuses to close a bot chat and names `attn bot remove`. While any of the three settings is off, closing a bot chat closes the chat and removes its bot. The bot folder stays in both cases.
- **Flow:** the Bots section appears in attention queue flow too, and a bot is never in the attention queue itself.
- **Module:** the Sessions module's `sessions` screen draws the same bot rows. In a tile, its button for a new bot opens the name field in the sidebar.

## Traps

- The usual stand-in for a chat never calls attn's tools, so the checks use `bot-agent`. It runs the file `on.<word>` in the bot folder when the user writes that word, and `on.<kind>` when a note of that kind arrives, keeping what each chat heard and what attn's tools answered. Because `bot-agent` names its model `default`, each chat also shows a line such as "Claude Code runs default instead of Opus 5.5".
- On a Linux display without an emoji font, a bot's emoji appears as an empty box, while the accessibility tree still holds the emoji itself.
- `attn bot remove` leaves the bot folder (`bots/<name>` in the Notebook) on disk. The checks delete their own bots' folders.
- When the app has not found a bot chat's harness, sending a message opens the model picker over the chat, and a chat with no messages yet can open the picker by itself. Press Escape to close the picker, and do not press "Download" in the picker or **Install** on the card. If no picker is open, Escape closes the failure card instead.
- After you repair a missing harness, the app can still count the harness as missing. If the next message opens the picker, press Escape and send the message again.
- Card keys contain ids that change with each run, so match them by ending, such as `change.revert`, `run.open`, or `line.head`. A row on the Workers tab uses `worker.<seed>`, without the name of its tile.
- The fields for instructions, skill steps, and skill files are editors whose keys contain a control character, so find them by role `multiline-text-input` and name, such as "Instructions".
- Setting `ATTN_AUTOMATION_SCHEDULE_INTERVAL=1s` in the daemon's environment makes it check for due routines every second, though schedules still use whole minutes.
- Because `modules_enabled` is on whenever bots are on, Home is the Home desktop, where a question's row has a key ending in `ask.<id>`.
- The title bar names a desktop's tiles only when that desktop has more than one, so put a second tile beside the bot chat to see the bot in the title bar.
- attn puts a new bot's chat on whichever desktop is on screen. If that is the Home desktop, the chat stays on screen when you go Home, so its messages never count as unread.
- Known fault: pressing a question on Home that arrived while Home was on screen opens the asks view over the bot chat. This happens in a chat short enough that the app had read it whole. The app closed the chat when Home opened, and takes the messages it kept for the whole chat. If you show the bot chat once after the question arrives, pressing the question goes to the card.
- Known fault: when a bot writes to a bot that cannot start, the line "No answer from <name>" does not open until the turn of the bot that wrote has ended.
- Known fault: `attn bot remove` leaves the bot page open, reading "This bot is no longer in this profile." The remove button on the bot page closes the page too.
- Known fault: during the first seconds of a run, before its agent starts working, attn can accept a second `attn routine run` for the same routine and run the prompt twice.

## By hand

- **A real model:** this check needs a signed-in Claude Code. Create a bot without instructions and send "hello". The bot asks what it is for and then writes its own description and instructions, which appear as cards.
- **A worker that is done:** let a worker finish its seed, then wait 15 minutes after the bot reads the result. `./attn session show` reports that attn closed the worker because its seed was harvested, while the row stays on the Workers tab.
