# Bots

A bot is a permanent agent the user messages at any time, with its own
instructions, one bot chat, routines and a folder in the Notebook. Experimental, behind
`bots_enabled`; [modules.md](modules.md) owns the bot page module and its screen
commands.

## Sub-features

- `bot-rows`: the sidebar's Bots section, one row per bot with its state and last line.
- `bot-make`: make a bot from the sidebar's inline box or `attn bot new`.
- `bot-edit`: rename a bot, or change its description, instructions or model.
- `bot-change`: each change of a bot's description or instructions is a numbered version, shown as a card in its chat with the changed lines. Revert brings back the text from before the newest change.
- `bot-remove`: remove a bot and its chat; its folder stays.
- `bot-page`: the bot's page beside its chat.
- `routine-edit`: make, list, read, change, remove or revert a bot's routine, on a cron or once at a set time.
- `routine-run`: when a routine is due, or on `routine run`, the bot runs its prompt in the routine chat, with the newest part of the bot chat. Its answer reaches the bot chat as a note, `NO_REPLY` hands over nothing, and `routine show` reads how each run ended.
- `routine-hidden`: a routine chat is in no sidebar, queue, Sessions screen or phone list, and its turn never opens.
- `bot-inbox-note`: what the inbox rings in a bot chat reaches the bot inside `<attn-note kind="inbox">` ([inbox.md](inbox.md)).

## How to get to it

Needs `bots_enabled`, `chat_agents_enabled` and `modules_enabled`.

### People

- Sidebar, in both flows (`native/crates/attn-app/src/sidebar/bots.rs`): "Make a bot" (`sidebar.bots.add`, then `sidebar.bots.name` and `sidebar.bots.make` or `sidebar.bots.cancel`), and a row `sidebar.bot.<id>` that opens the bot chat.
- The bot chat's page button, `tile.<pane>.bot.page` (`native/crates/attn-app/src/desktop/view.rs`).
- Palette (`native/crates/attn-app/src/palette/commands.rs`): `module-tile-bots/page` ("Show Bot in a tile").
- A change card in the bot chat (`internal/modules/builtin/bots/change.luau`): **Revert** on the newest change of a text, and **Open instructions** or **Open profile**, which open the page on that tab. The element keys end in `change.revert` and `change.open`; `bridge tree` gives them whole.
- The Bots page removes a bot (`attn.run("bot.remove")` in `internal/modules/builtin/bots/page.luau`).
- Their own shell: the verbs below.

### Agents

- `attn bot ls|show|new|set|revert|remove` and the `bot_*` script functions (`internal/catalog/content/bot.yaml`).
- `attn routine ls|show|new|set|remove|run|revert` and the `routine_*` script functions (`internal/catalog/content/routine.yaml`), each with `--bot <bot>`, which the bot's own agent leaves out.
- `bot: <id>` in an automation's definition, beside `member` and `launch`; `attn automation list` shows routines with their bot ([automations.md](automations.md)).
- Prompts: a run's prompt (`internal/prompts/content/automation/routine-run.md`), the note with its result (`internal/prompts/content/automation/routine-result.md`) and the inbox note (`internal/prompts/content/session/inbox-note.md`).

### Triggers

- The scheduler's tick starts a due run (`internal/daemon/routine_runs.go`). A run due while the routine chat works is cancelled.
- Hourly retention closes a removed routine's chat with it, 14 days after its removal or its newest run.

## Driving it

Preconditions:

- The baseline instance with its app. Run `./attn settings set` for `modules_enabled`, `chat_agents_enabled` and `bots_enabled`, each to `true`. Chats run `mockClaudeChat.mjs`.

- **Make from the sidebar.** Run `bridge press '{"target":{"key":"sidebar.bots.add"}}'`, `bridge type '{"target":{"key":"sidebar.bots.name"},"text":"Audit bot"}'` and `bridge press '{"target":{"key":"sidebar.bots.make"}}'`. `./attn bot ls` lists it, and `bridge tree` shows `sidebar.bot.<id>`.
- **Message it.** Press the row, type into `tile.<pane>.chat.composer` with `bridge type` and press `Enter`. `./attn bot ls` and the row's subtitle show the reply's last line.
- **Edit and read.** Run `./attn bot set "Audit bot" --description "probe"`, `printf 'Be brief.' | ./attn bot set "Audit bot" --instructions-file -` and `./attn bot show "Audit bot"`: it prints both.
- **Change and revert.** After two `bot set --instructions-file` runs, the chat shows a card for each, and `./attn bot show "Audit bot"` lists the kept versions. Press the newer card's `change.revert`, or run `./attn bot revert "Audit bot" instructions`: a new card "Reverted instructions" shows, and the reverted card has the ↺ mark and no buttons. After an eleventh change, the oldest cards show their text line alone.
- **The page.** Press `tile.<pane>.bot.page`, or pick "Show Bot in a tile" in the palette.
- **A routine.** Run `./attn routine new --bot "Audit bot" --name "Rent check" --cron "0 9 * * *" --prompt "Say hello."` and `./attn routine run --bot "Audit bot" "Rent check"`. `./attn routine show --bot "Audit bot" "Rent check"` reads the run `answered` with the answer's first line, the bot chat shows "From the routine Rent check" once the bot replies, and `bridge tree` shows no row named "Rent check".
- **Remove.** Run `./attn bot remove "Audit bot"`: it prints that the bot folder stays, and the row leaves.
- **Proof.** Keep each command's output and a `bridge shot` of the row and the chat.

## Contexts

- **Profiles**: a bot belongs to one profile; outside attn, pass `--profile` when several exist.
- **Flow**: the Bots section shows in the desktop and queue sidebars, and bot chats never join the queue.

## Tests

- Wire: `internal/daemon/bot_wire_test.go`, `internal/daemon/bot_turn_wire_test.go`, `internal/daemon/bot_change_wire_test.go`, `internal/daemon/bot_standing_text_wire_test.go`, `internal/daemon/routine_wire_test.go`, `native/crates/attn-app/tests/wire/bots.rs`, `native/crates/attn-app/tests/wire/bot_change_cards.rs`
- Stack: `internal/daemon/bot_stack_test.go`

## Gotchas

- With any of the three settings off, the sidebar section is gone and `attn bot` refuses, naming the setting.
