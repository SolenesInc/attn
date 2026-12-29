# Bots

A bot is a permanent agent the user messages at any time, with its own
instructions, one bot chat, routines and a folder in the Notebook. Experimental, behind
`bots_enabled`; [modules.md](modules.md) owns the bot page module and its screen
commands.

## Sub-features

- `bot-rows`: the sidebar's Bots section, one row per bot with its state and the first line of its last message, where each seed, agent and bot that the line links to has the mark of its state.
- `bot-make`: make a bot from the sidebar's inline box or `attn bot new`. A bot whose agent does not start is made all the same: its chat opens with the card "<bot> did not start", and `attn bot new` answers with the reason in `start_error`. An error from before the bot exists, such as a taken name, shows in the box and makes nothing.
- `bot-waits`: the row's dot has the colour of a session that waits for the user after a new bot, a message or a routine's run did not start. It stays through a look at the chat and a restart, until an agent of the bot starts. A routine's start does not clear it while the bot chat ends in a failure, or when the bot waits for an answer to its question.
- `bot-edit`: rename a bot, or change its description, instructions or model.
- `bot-change`: each change of a bot's description or instructions is a numbered version, shown as a card in its chat with the changed lines. Revert brings back the text from before the newest change.
- `bot-interview`: a bot with no instructions asks what it needs to know in its chat, then writes its description and instructions itself.
- `bot-question`: an ask the bot opens from its own chat shows there as a card, which the user answers in place or in the Asks panel.
- `worker-question`: an ask of an agent that the bot started goes to the bot as a note, and no list of the app or a phone has it. The bot answers with `ask_answer`. After `ask_pass`, a turn that ends without either, or a bot that cannot start, it is a card in the bot chat and rings the phone. The bot gets a note of the user's answer.
- `routine-question`: the question of an agent that a routine started goes to that routine's chat first, with the same two commands. What that chat passes or leaves goes to the bot chat, in a note that names the routine, and only from there to the user.
- `unread-count`: a bot has `unread`, the number of its messages, open questions and failed routine runs since the user last saw its chat or settled its turn. Modules read it on the bot, a phone on its chat's session. An answered or withdrawn question no longer counts. The chat counts as seen while a visible app or a connected phone shows it; a phone app out of view is not connected.
- `routine-asks`: a question that the routine's own chat asks the user is a card in the bot chat, and the bot's last line is "Asked you: …" until it is answered. The answer goes to the routine's chat. A card that comes while the bot writes a reply leaves the reply in place.
- `routine-question-name`: in the bot chat, the small line of that card has the routine's name before the subject, as "Monday tidy-up · Delete the 2023 backups?". A larger card, such as one with two questions, has the name alone on a line above its title. The name follows a rename, and the Asks panel does not show it.
- `bot-remove`: remove a bot and its chat; its folder stays.
- `bot-page`: the bot's page beside its chat, in a tile titled with the bot's name.
- `routine-edit`: make, list, read, change, remove or revert a bot's routine, on a cron or once at a set time. It runs on the home's clock unless it names a time zone.
- `routine-page`: the page's Routines tab lists a bot's routines with their state, schedule and switch, and makes, changes, runs and removes them. A routine that was removed, or whose one time has passed, leaves the list.
- `routine-change`: each change of a routine is a change card in the bot chat. Revert undoes the newest one, and on a removal brings the routine back. After a change that the bot did not make, its next prompt starts with a note of the lines removed and added, which the chat does not show.
- `routine-failed`: a run that could not finish places one line in the bot chat with why and **Open run**. A run whose agent did not start says "did not start" instead: a press unfolds the whole error with **Run now** under it, and the bot's row keeps the bot's last reply. Either way the bot's row reads unread and the phone rings, unless the user has the chat in front.
- `routine-run`: when a routine is due, or on `routine run`, the bot runs its prompt in the routine chat, with the newest part of the bot chat and the lines that others changed in the routine since the last run. When the run ends, however it ends, the bot chat gets the last `routine_report` as a note, and nothing without one. `routine show` reads how each run ended.
- `routine-skip`: a run lasts until its chat is done and no worker below it is open with an unfinished seed; a worker that waits for a date or a message does not count. A time that comes before that is skipped. The app's list and `routine show` have one line for skipped times in a row, such as "Skipped 3 times: the previous run hadn't finished"; `routine ls` has none.
- `bot-chat-shows`: a bot chat shows the person's messages, what the bot sends with `say`, its cards, calls that wait on an answer, and failed or stopped runs, and none of the bot's other work (`Options::bots_own`, `rust/attn-harness/src/timeline/project.rs`). A turn that sent nothing shows its newest text once it ends, unless the bot asked a question or placed a card in it.
- `bot-no-branches`: a bot chat and a routine chat only go on from their end. They have no **Edit**, versions or tree, and Esc twice in the composer changes nothing. The home sends their state without `place`, and refuses a message that names an earlier one. A worker's chat keeps its branches.
- `turn-hide`: `turn_hide`, in a bot chat's turn that a note started and the user did not write in. A bot chat shows the words of such a turn when the turn is done, and the working state until then. After `turn_hide` it shows none of them on the app or a phone, while cards and calls that wait still show.
- `routine-hidden`: a routine chat is in no sidebar, queue, Sessions screen or phone list, and its turn never opens.
- `worker-hidden`: a worker, also one that a routine's chat started, starts without a tile, is in no sidebar, queue, Sessions screen or phone list, and its turn never opens by itself.
- `bot-row-waiting`: while a question that the bot passed on, or one of its own, is open, its row in the sidebar shows their number, and an idle bot takes the waiting colour there, in the header of its chat, on Home, on the shelf and in the shelf's peek. In a run it keeps the working colour. The count goes with the answer, not when the user reads the chat.
- `bot-question-header`: the header of a bot's chat shows the oldest open question of the bot, its workers and its routines, and "+N" for the others. A narrow tile shows only the "?". A press brings the card of that question into sight and lights its border for a moment.
- `workers-line`: a bot's chat shows the workers of each request in one line under the message that started them, with the state of each and a row for each when open. The line shrinks once every worker is over and the user has read what the bot wrote after the last result, and is full again when a worker comes back.
- `workers-tab`: the page's Workers tab lists the workers that the bot and its routines started, under Needs you, Working and Earlier. The workers of one request share a row, and so do those of one routine. The search finds a worker by its task or its result.
- `workers-answers`: under a worker's row, the newest question that its bot answered, with the answer and the reason. An arrow on the row shows the earlier ones.
- `bot-inbox-note`: what the inbox rings in a bot chat reaches the bot inside `<attn-note kind="inbox">` ([inbox.md](inbox.md)).

## How to get to it

Needs `bots_enabled`, `chat_agents_enabled` and `modules_enabled`.

### People

- Sidebar, in both flows (`native/crates/attn-app/src/sidebar/bots.rs`): "Make a bot" (`sidebar.bots.add`, then `sidebar.bots.name` and `sidebar.bots.make` or `sidebar.bots.cancel`), and a row `sidebar.bot.<id>` that opens the bot chat. The Sessions module's `sessions` screen (`internal/modules/builtin/sessions/sessions.luau`) draws the same section in the sidebar and in a tile: its "Make a bot" is `sidebar.rule.bots.add`, and its rows lie in the list `sidebar.bots.list` as `sidebar.bots.list/<id>`. A tile's "Make a bot" opens the name card in the sidebar.
- The icon button "Open <name>'s details" in the bot chat's header, `tile.<pane>.bot.page` (`native/crates/attn-app/src/desktop/view.rs`). It opens the page on the Workers tab while a worker is busy.
- Palette (`native/crates/attn-app/src/palette/commands.rs`): `module-tile-bots/page` ("Show Bot in a tile").
- A change card in the bot chat (`internal/modules/builtin/bots/change.luau`): **Revert** on the newest change of a text, and **Open instructions**, **Open profile**, or **Open routine**, which open the bot page to that tab even when the page is already open. The element keys end in `change.revert` and `change.open`; `bridge tree` gives them whole.
- The page's Routines tab, `tab.routines` (`internal/modules/builtin/bots/routines.luau`, with `when.luau` for the schedule).
- The page's Workers tab, `tab.workers` (`internal/modules/builtin/bots/worker_list.luau`): the search is `workers.search`. A press on a row `worker.<seed>` opens that worker beside the chat, or its question while it needs the user. A press on a shared row, `workers.<request seed>` or `workers.routine-<id>`, shows its workers. The row of a closed worker shows its card, or its seed once its conversation is deleted.
- The line of a run that did not start (`internal/modules/builtin/bots/run.luau`): it folds and unfolds by a press, or by `Space` while `Tab` has it in focus, and **Run now** under its error starts the routine. The element keys end in `run.fold` and `run.again`.
- **Open run** on a failed run's line (the same file) and on a row of a routine's Runs: each shows the routine chat beside the bot chat. Closing its tile only takes it off the desktop.
- A worker is an agent that a bot started from its own chat or a routine's, or that one of its workers started. Its results and failures go to the chat that started it, so of a routine's worker the bot chat hears only what the routine reports. Closing its tile, or the desktop it is on, only takes it off the desktop and it works on. The sessions list shows it: Focus on its row puts its own terminal or chat beside the bot chat, and **Close session** in the row's `···` menu (`ledger.row.<id>.more`) ends it.
- When the user closes a worker whose seed is not finished, attn tells only the agent that created it: the bot's chat, the routine's chat, or another worker, which a wait's closed session wakes for. When the worker that created it is closed for good, attn tells nobody. A close by an agent tells nobody.
- The line of a request's workers in the bot chat (`internal/modules/builtin/bots/workers.luau`): a press, or `Space` with `Tab` on it, opens the rows, and a press on a row opens that worker beside the chat. The element keys end in `line.head` and `line.worker.<seed>`.
- While the bot has no instructions, its chat says "Tell <name> what it is for." when it is empty, or when it holds only the folded lines of failed starts and their "continued" notices, as after a **Retry** that worked. **Or write instructions** (`tile.<pane>.bot.write_instructions`) opens the page.
- A question card in the bot chat (`internal/modules/builtin/bots/question.luau`): a press on a choice answers. The element keys end in `question.ask/<ask>.asks.q.<key>.choice.<n>`; `bridge tree` gives them whole. The Asks panel and the phone answer the same ask ([asks.md](asks.md)).
- The question in the header of a bot's chat, `tile.<pane>.ask` (`native/crates/attn-app/src/chat/question.rs`): a press goes to the question's card, also when the chat has not read back to it yet, and opens the Asks panel when the chat has no card of it. The pointer over it shows all the questions it counts, in `tile.<pane>.ask.popover`.
- The Bots page removes a bot (`attn.run("bot.remove")` in `internal/modules/builtin/bots/page.luau`).
- Their own shell: the verbs below.

### Agents

- `attn bot ls|show|new|set|revert|remove` and the `bot_*` script functions (`internal/catalog/content/bot.yaml`).
- `attn routine ls|show|new|set|remove|run|revert` and the `routine_*` script functions (`internal/catalog/content/routine.yaml`), each with `--bot <bot>`, which the bot's own agent leaves out.
- `say` (`internal/catalog/content/say.yaml`), a tool of its own in a bot chat. No script function and no CLI verb has it, and `skill()` lists it only there.
- `ask_answer` and `ask_pass` (`internal/catalog/content/ask.yaml`), tools of their own in a bot chat, as `say` is.
- `bot: <id>` in an automation's definition, beside `member` and `launch`; `attn automation list` shows routines with their bot ([automations.md](automations.md)).
- Prompts: the text every bot reads, with what a note from attn is and when to make a routine (`internal/prompts/content/bots/bot-tools.md`), when a bot's own chat starts workers and what it does with their questions and results (`internal/prompts/content/bot-chats/bot-workers.md`), the same for a routine's chat (`internal/prompts/content/bot-routines/workers.md`), what a worker reads first, which holds its rules on asking and on other agents in place of the ones other agents share (`internal/prompts/content/bot-workers/worker.md`), a run's prompt (`internal/prompts/content/automation/routine-run.md`), what it says of a changed routine (`routine-changed.md`, `routine-reverted.md` and the `change-*.md` files beside it, and `routine-note.md` for the bot chat), the note with its result (`internal/prompts/content/automation/routine-result.md`) the inbox note (`internal/prompts/content/session/inbox-note.md`), and the notes of a worker's question and of the user's answer to it (`worker-question.md` and `worker-answer.md` in `internal/prompts/content/ask/`).

### Triggers

- The scheduler's tick starts a due run (`rust/attnd/crew/src/routine_runs.rs`). A run due while the routine chat works is cancelled.
- Hourly retention closes a removed routine's chat with it, 14 days after its removal or its newest run, and never while a worker of it is open.

## Driving it

Preconditions:

- The baseline instance with its app. Run `./attn settings set` for `modules_enabled`, `chat_agents_enabled` and `bots_enabled`, each to `true`. Chats run `mockClaudeChat.mjs`.

- **Make from the sidebar.** Run `bridge press '{"target":{"key":"sidebar.bots.add"}}'`, `bridge type '{"target":{"key":"sidebar.bots.name"},"text":"Audit bot"}'` and `bridge press '{"target":{"key":"sidebar.bots.make"}}'`. `./attn bot ls` lists it, and `bridge tree` shows `sidebar.bot.<id>`.
- **Message it.** Press the row, type into `tile.<pane>.chat.composer` with `bridge type` and press `Enter`. `./attn bot ls` and the row's subtitle show the reply's first line. When that line links to a seed, an agent or a bot (`attn://seed/<id>`, `attn://session/<id>`, `attn://bot/<id>`), the row draws a mark before each name, and `./attn bot ls --json` gives its place in `last_line_mentions`. A message whose agent does not start shows a card headed "<bot> did not start" ([harnesses.md](harnesses.md), "A chat whose agent does not start").
- **Edit and read.** Run `./attn bot set "Audit bot" --description "probe"`, `printf 'Be brief.' | ./attn bot set "Audit bot" --instructions-file -` and `./attn bot show "Audit bot"`: it prints both.
- **Change and revert.** After two `bot set --instructions-file` runs, the chat shows a card for each, and `./attn bot show "Audit bot"` lists the kept versions. Press the newer card's `change.revert`, or run `./attn bot revert "Audit bot" instructions`: a new card "Reverted instructions" shows, and the reverted card has the ↺ mark and no buttons. After an eleventh change, the oldest cards show their text line alone.
- **Question in the header.** With an open ask from the bot chat, one from a worker that the bot passed on, and one from a routine chat, `tile.<pane>.ask` is named `Open ask: <oldest subject>, and 2 more`. Scroll the chat to its end and press it: the card of the oldest is in sight and its border is lit for under two seconds. Answer it: the header names the next. Answer all: the key is gone.
- **Question and answer.** Save `:::question` with a prompt and two to four `- [ ]` choices to `ask.md` and run `./attn ask --session <chat> --file ask.md`, with the chat id from `./attn bot show`: the card shows in the chat. While the question is open and the bot wrote nothing after it, `./attn bot ls` and the row read `Asked you: <question>`. Press a choice: the choice is marked, the title bar's ask count falls, the bot gets `The user answered "<question>": <choice>`, and the chat shows no message of the user's for it. Ask again and answer in the Asks panel: the card shows that choice too. Ask again and run `./attn ask close <ask> --session <chat>`: the card goes back to its text line.
- **The page.** Press `tile.<pane>.bot.page`, or pick "Show Bot in a tile" in the palette.
- **A routine.** Run `./attn routine new --bot "Audit bot" --name "Rent check" --cron "0 9 * * *" --prompt "Say hello."` and `./attn routine run --bot "Audit bot" "Rent check"`. `./attn routine show --bot "Audit bot" "Rent check"` reads the run `no_reply` with the answer's first line, the page's Runs show it with ○, and the bot chat shows nothing of it. A run whose agent calls `routine_report` reads `answered` with the report's first line, and the bot chat shows what the bot sends about it. `bridge tree` shows no row named "Rent check".
- **A routine on the page.** Open the page, press `tab.routines`, then `routine.new`. Fill `routine.name.input`, press a `routine.kind.<every|days|monthly|once|cron>`, fill `routine.prompt.input` and press `routine.save`: the list and `./attn routine ls --bot "Audit bot"` show it, and the chat shows "Made the routine …". Press `routine.<id>.open`, then `routine.run`, `routine.shown.switch`, `routine.edit` or `routine.remove`. Change the routine with `./attn routine set` while its form is open, and `routine.save` is refused with the form's text kept.
- **A routine's time zone and missed runs.** Run `./attn routine set "Rent check" --bot "Audit bot" --time-zone America/New_York --catch-up skip`: the list, the routine's page and the change card end the schedule with ", New York time · Skip missed runs", and the form shows "New York time" beside the schedule. `./attn routine set "Rent check" --bot "Audit bot" --time-zone ''` puts the routine back on the home's clock.
- **A run that fails.** Give the stand-in an error for the routine's prompt, press `sidebar.home`, and run `./attn routine run --bot "Audit bot" "Rent check"`: the row reads `unread, idle` in `bridge tree` with the line. Open the chat and press the key ending in `run.open`.
- **A run that does not start.** Give the chat's harness an executable that is gone, as in [harnesses.md](harnesses.md), "A chat whose agent does not start", and run the routine: the chat shows "Rent check · <time> · did not start", and the row reads `waiting_input` and keeps the last reply. Press the key ending in `run.fold`, set the executable back and press the one ending in `run.again`: the routine runs, and the row reads `idle`.
- **A key attn cannot read.** Stop the daemon, run `chmod 000` on the instance's `agent-key` and start the daemon: `./attn bot new Quill` makes the bot and prints `did not start: attn cannot read its key for agent tools: open …: permission denied` and `to try again: message the bot, or press Retry in its chat`. Its chat shows the card with that error, `bridge tree` reads `waiting_input` on its row, and a message to another bot ends in the same card. In Quill's chat, **Retry** (`tile.<pane>.chat.retry`) keeps one card while the file is unreadable. After `chmod 600`, **Retry** starts the bot without a restart, its row reads `idle`, and the card folds to a line with "Tell Quill what it is for." below it. With `damaged` as the file's content at the start, the daemon writes a new key and logs it.
- **Remove.** Run `./attn bot remove "Audit bot"`: it prints that the bot folder stays, and the row leaves.
- **Proof.** Keep each command's output and a `bridge shot` of the row and the chat.

## Contexts

- **Profiles**: a bot belongs to one profile; outside attn, pass `--profile` when several exist.
- **Flow**: the Bots section shows in the desktop and queue sidebars, and bot chats never join the queue.

## Tests

- Wire: `internal/daemon/bot_wire_test.go`, `internal/daemon/bot_turn_wire_test.go`, `internal/daemon/bot_change_wire_test.go`, `internal/daemon/bot_standing_text_wire_test.go`, `internal/daemon/bot_worker_texts_wire_test.go`, `rust/attn-testworld/tests/wire/bot_worker_rules.rs`, `internal/daemon/bot_tools_refusal_wire_test.go`, `internal/daemon/bot_question_wire_test.go`, `internal/daemon/bot_workers_line_wire_test.go`, `internal/daemon/bot_chat_texts_wire_test.go`, `internal/daemon/bot_say_wire_test.go`, `internal/daemon/routine_wire_test.go`, `internal/daemon/routine_worker_wire_test.go`, `internal/daemon/routine_zone_wire_test.go`, `internal/daemon/routine_cards_wire_test.go`, `internal/daemon/routine_changes_wire_test.go`, `internal/daemon/automation_states_wire_test.go`, `native/crates/attn-app/tests/wire/bots.rs`, `native/crates/attn-app/tests/wire/module_sidebar_bots.rs` (attn's own section and the Sessions module's, driven alike), `native/crates/attn-app/tests/wire/bot_change_cards.rs`, `native/crates/attn-app/tests/wire/bot_question_header.rs`, `native/crates/attn-app/tests/wire/bot_workers_line.rs`, `native/crates/attn-app/tests/wire/bot_workers_tab.rs`, `native/crates/attn-app/tests/wire/bot_routines.rs`, `native/crates/attn-app/tests/wire/ask_parts.rs`
- Stack: `internal/daemon/bot_stack_test.go`

## Gotchas

- `bridge type` puts every key into one frame. A long text redraws a module's screen past its node limit and the screen stops, so focus the field and use `bridge compose '{"text":"…"}'`.
- With any of the three settings off, the sidebar section is gone and `attn bot` refuses, naming the setting.
- A worker counts as over for the line of its request when its seed is closed, or when the worker was closed before that and no wait opens it again. The line waits only for results that are the bot's to tell, so not for a worker that was stopped, nor for a seed that the user handed to another agent.
