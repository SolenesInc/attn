# Bots

A bot is a permanent agent that the user messages at any time. It has its own instructions, one bot chat, a folder in the Notebook, and routines, which are prompts it runs on a schedule. A bot can start other agents, its workers, and it answers their questions before the user has to. Bots are experimental: they need `bots_enabled`, `chat_agents_enabled` and `modules_enabled`, and with any of the three off the sidebar has no Bots section and `attn bot` names the setting that is off.

- **People:**
  - The Bots section of the sidebar has one row for each bot and the button that makes a bot. The row shows the first line of the last message, and marks what the bot does: dots over the picture while the bot itself is busy, a light around the picture while a worker or a routine works for it, a number for unread messages, a "?" while a question waits, and a dot in the failed color while the bot chat rests on a failure.
  - The bot chat shows the user's messages, what the bot sends with `say`, and cards. A card shows a question, a change of the bot's instructions or routines, the workers of one request, the messages with another bot, or a run that failed. The chat leaves out the rest of the bot's work. While the bot works on a message of the user, three dots stand below its last words, and no line counts the seconds.
  - The bot's picture in the header of the bot chat has the same dots and the same light as the picture in its row, and the name of `tile.<pane>.state` says it in words. The header also names the oldest open question and counts the others. When you press it, the chat goes to the card of that question and lights its border for a moment.
  - The details button in that header opens the bot's page beside the chat, with the tabs Profile, Instructions, Routines and Workers. The page opens on Workers while a worker is busy.
  - A paired phone shows the same page from the "i" at the top of the bot chat, but only to read. There a press on a worker opens its terminal or its chat.
  - In their own shell, people run `attn bot` and `attn routine`, with `--bot` on each routine command.
- **Agents:**
  - A bot changes itself and its routines with the `bot_*` and `routine_*` functions, and leaves out which bot it means.
  - Four tools exist only for bots: `say` and `bot_msg` in the bot chat, and `ask_answer` and `ask_pass` in the bot chat and in its routines' chats.
  - What a bot must read without the user having written it, such as a worker's question or a change of its instructions, reaches it as an `<attn-note>` at the start of its next prompt. The chat does not show the note. `turn_hide` keeps the bot's own words about such a note out of the chat too.
  - The texts that bots, routines and workers read are in `internal/prompts/content/` under `bots`, `bot-chats`, `bot-routines` and `bot-workers`.
- **Triggers:**
  - The daemon looks for due routines once a minute, so a run starts up to a minute after its time.
  - A worker's question goes to the chat that started the worker. When the bot passes the question on, ends its turn without an answer, or cannot start, attn asks the user.
  - attn closes a worker 15 minutes after the bot has read its result.

## Differs

- **A press on a question (`bot-question-press`):** a press on a question of a bot, its worker or its routine opens the bot chat at the question's card, also from Home, from another agent's marker and from a module. Only the Asks button, its shortcut and the palette open the Asks panel, which lists the same questions. When the chat has no card for a question, the press opens the panel.
- **Routines and the bot chat:** a routine runs in a chat of its own. The run reads the messages that came into the bot chat since the last run, at most the newest 40, and the bot chat hears of the run only through `routine_report`, or when the run fails. The question of a routine's worker goes to the routine first, then to the bot, and then to the user. The answer to a question that the routine itself asks goes to the routine, and the bot does not hear of it.
- **What a run belongs to:** a run goes on until its chat is done and every worker it started has finished its seed or waits for a date or a message. A time that comes before that is skipped, and `attn routine run` is refused. The page and `attn routine show` count skipped times in one line, and `attn routine ls` does not show them.
- **Missed times:** when attn did not run at a routine's time, the routine runs once after the start. A routine with `--catch-up skip` runs only when it is less than five minutes late.
- **Time zone:** a routine follows the clock of the home, unless it has a time zone of its own, which then shows after its schedule.
- **Failures:** a run that ends with an error leaves a line with **Open run** and counts as an unread message. A run whose agent did not start leaves a line that unfolds to the error and **Run now**, and the row shows the "?" until an agent of the bot starts. When the agent of the bot chat itself does not start, the chat shows the card "Agent did not start" with **Details** and **Retry**, and the row shows as failed instead.
- **Messages between bots:** both chats show one line for the messages that belong together, and it says what came last from the side of that chat. A press on the line opens every message in place. The line is no message of the bot, so the unread number, the last line of the row and the phone's notifications leave it out. Questions to several bots in one turn share one line in the chat of the bot that asks. While the other bot has a question open for the user, the line shows that question and a "?" that leads to it.
- **Changes:** the bot gets a note about a change that somebody else made, and none about its own. Only the newest change of a text has **Revert**. attn keeps the newest 10 versions of the description and of the instructions, and the card of an older change shows only its title.
- **Lists of agents:** a bot's workers and its routines' chats are in no sidebar, queue or palette. The sessions list has them, and there **Focus** opens one and **Close session** ends it. Closing the tile of a worker only takes it off the desktop.
- **Who hears of a closed worker:** when the user closes a worker before its seed is finished, attn tells the chat that started it. When an agent closes the worker, attn tells nobody.
- **Earlier messages:** a bot chat and a routine's chat only go on from their end, so they have no **Edit** and no branches. A worker that runs as a chat has them.
- **Harnesses:** a routine's chat uses the harness, model and effort that the bot chat has when the run starts. A Claude Code bot reads changed instructions as its new system prompt with its next message.
- **Closing a bot chat:** attn refuses to close a bot chat and names `attn bot remove`. While `bots_enabled` is off, attn closes the chat and removes its bot. The folder stays in both cases.
- **Flow:** the Bots section is also in the attention queue flow, and a bot is never in the queue itself.
- **Module:** the Sessions module's `sessions` screen draws the same rows. In a tile, its button for a new bot opens the name field in the sidebar.

## Traps

- To make the bot and the routine that [asks.md](asks.md) calls "A routine", turn on the three settings, and run `./attn bot new "Audit bot"`, `./attn routine new --bot "Audit bot" --name "Rent check" --cron "0 9 * * *" --prompt "Say hello."` and `./attn routine run --bot "Audit bot" "Rent check"`.
- The usual stand-in for a chat never calls attn's tools. The checks use their own, `bot-agent`, which runs the file `on.<word>` in the bot's folder when the user writes that word, and `on.<kind>` when a note of that kind comes. It keeps what each chat heard, and what attn's tools answered.
- `attn bot remove` keeps the folder, `bots/<name>` in the Notebook. The checks delete the folders of their own bots.
- When attn does not find the harness of a bot chat that holds no message yet, the model picker opens over the chat by itself. Press Escape, and do not press "Download" there or **Install** on the card.
- The keys of the cards hold ids that change with each run, so find a key by how it ends, such as `change.revert`, `run.open` or `line.head`. A row on the Workers tab has the key `worker.<seed>`, without the name of its tile.
- `ATTN_AUTOMATION_SCHEDULE_INTERVAL=1s` in the daemon's environment makes it look for due routines every second. A schedule still has whole minutes.
- Known fault: a press on Home on a question that came while Home was on screen opens the Asks panel over the bot chat. The app closed the chat when Home opened, and it takes the messages that it kept for the whole chat. Show the bot chat once after the question came, and the press goes to the card.
- Known fault: `attn bot remove` leaves the bot's page open, and the page then reads "This bot is no longer in this profile." The page's own button for removing the bot closes it.
- Known fault: for the first seconds of a run, until its agent starts to work, attn takes a second `attn routine run` for the same routine, and the prompt runs twice.

## By hand

- **A notification on the phone:** this check needs a paired phone ([phones.md](phones.md)). Put the app on Home, and let a bot send a message, ask a question, and fail a run. The phone rings for each of the three. It does not ring while the bot chat is on screen in the app.
- **An answer from the phone:** this check needs the same phone. Answer a bot's question there. The card in the bot chat shows the same choice, and the bot gets one answer.
- **A real model:** this check needs a signed-in Claude Code. Make a bot without instructions and write "hello". The bot asks what it is for, and then writes its own description and instructions, which show as cards.
- **A worker that is done:** let a worker finish its seed, and wait 15 minutes after the bot has read the result. `./attn session show` says that attn closed the worker because its seed was harvested, and the row on the Workers tab stays.
- **A removed routine:** its chat and its runs go 14 days after the removal or the newest run, whichever is later. `TestOldRoutineRunsGoAndARemovedRoutinesChatClosesWithIt` in `internal/daemon/routine_wire_test.go` moves the clock to prove it.
- **A bot's details on the phone:** this check needs the same phone. Press the "i" at the top of a bot's chat. Every tab of the page opens, and none has a button that changes something. While a worker is busy, the page opens on Workers, and a press on the worker opens its terminal.
- **The dots below a bot's last words:** no element has a key for them, so `bridge shot` shows them. They stay after the first `say` of a turn that the user started, and a turn that a note started has none. `three_dots_stand_below_a_bots_last_words_until_it_is_done_with_the_persons_message` in `native/crates/attn-app/tests/wire/bots.rs` proves both.
- **More than one worker for a request:** a request with several workers has one line that opens to a row for each, and the Workers tab folds them into one row. `native/crates/attn-app/tests/wire/bot_workers_line.rs` and `bot_workers_tab.rs` draw both.
