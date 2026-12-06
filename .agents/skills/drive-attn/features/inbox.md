# Inbox

Messages, seed updates and quick captures addressed to an agent or a mailbox.
A ring prompts the agent to read them, like a push notification. A sender saves
an item for an address. An address is either a session or a mailbox. A mailbox
is a crew member, the chief or a seed's tender, and whichever session holds that
job reads it. attn then decides when to ring. When attn rings, it types what the
user wrote into the conversation as the user's message, and a 📬 line for the
other items follows in a ring of its own. The agent reads those items with `attn agent inbox`. Items
are durable and stay unread until read, typed, withdrawn or replaced.
`internal/inbox/` and `internal/daemon/inbox_delivery.go` hold the delivery rules. This file shows how to drive them.
See [agent-state.md](agent-state.md) for reading another agent's screen with
`attn agent peek`, and see [queue-flow.md](queue-flow.md) for what a ring's run
does to the queue.

## Sub-features

- `peer-message`: one agent sends another a message. The sender gets a receipt at once.
- `peer-turn`: `--steer` puts a message into a working agent's running turn at its next step, `--interrupt` stops the turn and starts the next one with it, and `--as-user` sends the text bare as the user's words. Claude with the mod, shared Codex, Sigma and app servers that declare `steer` or `interrupt` take them; a typed session, a plugin driver and a server without the ability queue it with the reason.
- `msg-status`: the sender checks whether its message is queued, notified or read, how a running turn took it, that the running turn still holds it (it reads `notified` until then), or that it arrived as the next prompt instead, and whether it went as the user.
- `inbox-read`: read up to 20 unread items, oldest first, or read a rung peer message again by id.
- `mailbox`: address a crew member, the chief or a seed, so the item follows whoever holds that job.
- `ring`: one doorbell per session for every mailbox it reads, with at most 3 attempts per item, 5 minutes apart. The 5 minutes count from the session's last doorbell, whichever of its mailboxes it rang for. What attn types, such as an answer, a quick capture or a message sent as the user or with a turn, is typed at once. A plain message waits for the read or the next doorbell. A read ends the session's doorbell, so the next item rings at once, and a session that was never rung, such as a crew member's next day, is rung at once. `agent inbox` shows one item per seed, even when the seed's update sits in several of the session's mailboxes.
- `inbox-guidance`: what attn tells agents about messages and rings.
- `claude-mod-delivery`: rings, annotations and returned user words reach a Claude session through the mod in `internal/claudemod/mod/`, and attn types only when the mod is not connected, when its own input waited out `harness.StopHold` after an Esc, or for the user's words while a Stop hook such as `/goal` keeps Claude's turn going ([using-claude-mod](../../../../docs/guide/reference/using-claude-mod.md)).

## How to get to it

### People

- No control of its own opens the inbox. People see a ring as the 📬 line in the agent's terminal, and the typed text of their own answers and quick captures there.
- **Settings → Attention queue**: "Quiet notifications in the queue" keeps a ring's run out of the queue. [queue-flow.md](queue-flow.md) has the recipe that drives it.
- Items people put in come through other features: an answer to an ask ([asks.md](asks.md)), a quick capture ([quick-capture.md](quick-capture.md)) and a change to a seed's authorization ([delegation.md](delegation.md)).
- Their own shell: `attn agent msg <target> "text" --source-session <id>` sends as that session, and `attn agent inbox --session <id>` reads as it.

### Agents

- `attn agent` (`cli/attn/src/commands/agent/`, `internal/catalog/content/agent.yaml`, handlers in `internal/daemon/commands_agent.go` and the `agent_*.go` files; each verb is also the tool `agent_<verb>`): `msg <session-or-member-or-seed> "text"` with `--source-session`, `msg-status <message-id>` with `--session`, and `inbox [message-id]` with `--limit` and `--session`. Each takes `--json`.
- Prompts: the ring's 📬 line (`internal/prompts/content/session/inbox-notification.md`, or `inbox-notification-tools.md` for a session with attn's tools), how `attn agent inbox` prints items (`session/inbox-item.md`, `inbox-more.md`, `inbox-empty.md`, `peer-message.md`), the quiet-run note (`session/inbox-quiet.md`) and the rules for reaching another agent in `attn skill --reference converse-and-observe` (`internal/prompts/content/skills/attn/references/converse-and-observe.md`).

### Triggers

- An item lands, an outstanding ring ends, or the agent reaches a safe prompt: attn rings the session that reads the address, retrying every 5 minutes up to 3 attempts per item (`ringSessionLocked` in `internal/daemon/inbox_delivery.go`, `internal/daemon/inbox.go`).
- An item for a crew member between sessions starts a session for the member first. [crew.md](crew.md) has the recipe that drives it.
- Seed mail that ends the seed's wait resumes a closed session tender first, when `garden.tender_resume` is on: a message to the seed, an answer, the withdrawal of one of the tender's asks, the user's answers to a view it opened, the supervisor's check on one of its delegates, a pull request watch update addressed to the seed, its deadline, a `--seed-closes` seed closing, or news about the seed or a direct child. Other seed updates wait in the seed's mailbox. Nobody holds a closed session's mailbox, so attn does not wait 5 minutes before the next resume, and the wait ends only once the tender has read what woke it ([garden.md](garden.md) `seed-wait`). A tender with an open ask does not close through `attn seed wait`, so an answer usually reaches an open session; a tender that set its wait with `--stay` and then closed itself is resumed by the answer.
- Seed updates ([garden.md](garden.md)), PR watch updates ([pull-requests.md](pull-requests.md)), answers ([asks.md](asks.md)), quick captures ([quick-capture.md](quick-capture.md)), authorization changes ([delegation.md](delegation.md)), crew notices ([crew.md](crew.md)) and the attention supervisor's notices ([queue-flow.md](queue-flow.md)) arrive through this inbox. Drive the events that cause them in each feature's file.

## Driving it

Preconditions:

- Use the baseline instance with the daemon only.
- Make a proof folder with `P=$(mktemp -d /tmp/drive-attn-inbox.XXXX) && echo "export P=$P" >> $DRIVE_ENV`.
- Make an agent folder with `A=$(mktemp -d /tmp/drive-attn-inbox-agent.XXXX) && echo "export A=$A" >> $DRIVE_ENV`, and save this fixture as `$A/.attn-mock-agent.json`. Both agents below run in it:

```json
{"version": 1, "turns": [
  {"includes": "unread items", "actions": [
    {"type": "attn", "args": ["agent", "inbox"]}]},
  {"includes": "status", "actions": [
    {"type": "capture", "name": "msg", "pattern": "status (\\S+)"},
    {"type": "attn", "args": ["agent", "msg-status", "{{msg}}"]}]},
  {"includes": "tell", "actions": [
    {"type": "capture", "name": "to", "pattern": "tell (\\S+)"},
    {"type": "attn", "args": ["agent", "msg", "{{to}}", "hello from the sender"]}]},
  {"includes": "tend", "actions": [
    {"type": "capture", "name": "seed", "pattern": "(s-[a-z0-9]+)"},
    {"type": "attn", "args": ["seed", "tend", "{{seed}}"]}]}
]}
```

- Start two agents with `wsctl add-session --cwd $A --agent claude --label inbox-a --id inbox-a` and the same with `inbox-b`. `<a>` and `<b>` are their terminal ids from `wsctl list`. `<message>` is the id a receipt prints.
- Settle inbox-b once: run `wsctl input --id <b> --text "ready" --enter`, wait until the `state:` line of `./attn agent peek inbox-b` stops reading `working`, and start the first step 30 seconds after the input. Wait for the same state before each later send to inbox-b, because a turn still running holds the ring back.

- **Message an agent.** Run `wsctl input --id <a> --text "tell inbox-b" --enter`. `./attn agent peek inbox-a` shows the receipt `notified: notified inbox-b (id <message>)`. The ring types the 📬 line into inbox-b, which reads its inbox: `./attn agent peek inbox-b` shows `📨 from inbox-a: hello from the sender` and the note that the message is from another agent, not the user.
- **The sender checks.** Re-read `./attn agent msg-status <message> --session inbox-a` until it prints `read: message <message> to session inbox-b`. Until inbox-b runs `attn agent inbox`, the command prints `notified`. Once inbox-a has settled, run `wsctl input --id <a> --text "status <message>" --enter`: peek on inbox-a shows the same `read:` line, asked as the agent.
- **Read again and read empty.** `./attn agent inbox <message> --session inbox-b` prints the same 📨 message again. `./attn agent inbox --session inbox-b` prints `inbox empty`, and with `--json` an empty `items` list and `remaining: 0`.
- **From the person's shell.** Run `./attn agent msg inbox-b "from the shell"`. It exits 2 with `no sender: this shell is not an attn session, so pass --source-session <id>`. Run `./attn agent msg inbox-b "from the shell" --source-session inbox-a`: the receipt says `notified`, and peek on inbox-b shows the 📨 line with that text.
- **By name.** Run `wsctl add-session --cwd /tmp --agent shell --label review-desk --id k1` and `--label Twin --id k2`, then `--label twin --id k3`. Ids that start with the name would match as an id prefix first. `./attn agent msg Review-Desk "by name" --source-session inbox-a` prints `queued` for `k1`. `./attn agent msg twin "x" --source-session inbox-a` exits 1 with `"twin" names 2 live sessions:` and both ids. `./attn agent msg review-desk "x" --source-session inbox-b` works, and `--source-session review-desk` exits 1, because a name never says who the caller is.
- **Refusals.** Run `./attn agent msg inbox-b "from the shell" --source-session inbox-a` again within 10 seconds: it prints `refused: you already sent that exact text to this session within the last 10s; say something new, or wait for a reply` and exits 1. `./attn agent msg inbox-a "me" --source-session inbox-a` prints `refused: that is this session; a message to yourself is not a conversation` and exits 1.
- **A seed's mailbox.** Plant a seed: `./attn seed plant "Inbox drive"` prints `<seed>  <slug>  Inbox drive`. Run `wsctl input --id <a> --text "tell <seed>" --enter`: peek on inbox-a shows `queued: queued (seed has no reachable tender; waits for its next tender)`. Run `wsctl input --id <b> --text "tend <seed>" --enter`. Thirty seconds after that input, peek on inbox-b shows the 📨 line from inbox-a: the item followed the seed to its new tender.
- **Typing holds the ring.** Type into inbox-b without submitting: `wsctl input --id <b> --text "hold on"`, then at once `./attn agent msg inbox-b "after typing" --source-session inbox-a`. The receipt is `queued (the user typed in the target moments ago; lands once the composer has been quiet for a while)`. Thirty seconds after the input, peek on inbox-b shows the 📬 line typed after `hold on` on the same prompt, then the 📨 line.
- **Read a few at a time.** Type into inbox-a without submitting, as above, so no ring prompts it to read. Run `./attn agent msg inbox-a "first" --source-session inbox-b --json`: the JSON has `status` `queued` and a `message_id`. Send `"second"` the same way without `--json`. `./attn agent inbox --session inbox-a --limit 1` prints the first 📨 item, then a line starting `1 more unread`. Every read marks what it returns as read, so `./attn agent inbox --session inbox-a --limit 1 --json` returns `second` in `items` with `remaining: 0`, and a plain `./attn agent inbox --session inbox-a` prints `inbox empty`. Submit inbox-a's prompt with `wsctl input --id <a> --text "" --enter`.
- **Through the Claude mod.** The baseline mock agent has no mod, so this recipe needs the real `claude` and a mock Anthropic API. `./scripts/test-go.sh --packages -run TestAgentMessageReachesRealClaudeThroughTheMod ./cmd/attnd` drives an idle delivery end to end: real `claude` with the embedded mod, an isolated `CLAUDE_CONFIG_DIR` that trusts the work folder, and `attn agent msg`. Claude's transcript row tells the paths apart: a ring handed to the mod has `origin` with `kind` `plugin` and `name` `attn`, plus `"asUser": true` when it carries the user's words, and a typed ring has neither. For messages held during a turn, Esc, permission questions and reloads, drive a non-production instance the way the test does. Start it with `ATTN_CLAUDE_EXECUTABLE` naming a wrapper that exports `CLAUDE_CONFIG_DIR`, `ANTHROPIC_BASE_URL` and `ANTHROPIC_API_KEY` and runs `claude`, built as [agent-tools.md](agent-tools.md)'s preconditions build theirs (`fakeclaudeapi.Start` in `internal/fakeclaudeapi/model.go` and `writeClaudeConfig` in `cmd/attnd/claude_mod_stack_test.go` build the mock model and the config), launch with `wsctl add-session`, send with `session_annotations_submit` through `wsctl request`, and read the result on the screen: a delivery through the mod shows "Prompt from the attn plugin", and a message sent while Claude works waits in the band above the prompt with "attn sends this when the turn ends" until the turn ends. A typed delivery shows neither. A Quick Capture needs the authenticated app; on a daemon-only instance write a token to `<data-dir>/browser-host-token` and send `quick_capture_send` with it as `browser_host_token` in a `native-app` hello.
- **Steer and interrupt.** Needs the real `claude` and `codex`. On a daemon-only instance, give `claude` and `codex` signed-in scratch homes and wrappers as [agent-tools.md](agent-tools.md)'s preconditions do, trusting the work folders you use here. Start a lead with `wsctl add-session --agent claude`, have it `attn delegate` a worker whose brief runs a long `sleep`, and have the lead run `attn agent msg <worker> --steer "…"` and `--interrupt "…"`. The receipts read `steered: …` and `interrupted: …`; the worker's transcript holds the steer as a `plugin_note` attachment at its next tool call, and the interrupt as a prompt with `origin` `kind` `plugin` right after a tool result that says the turn was ended to deliver it. `--as-user` gives `"asUser": true` and the bare text. Seed `s-w8vjqt` holds a full run. For Codex and Sigma, add `ATTN_SIGMA_EXECUTABLE` (a wrapper that runs `bun <sigma checkout>/packages/sigma/src/main.ts`), a `$ATTN_TOOL_HOME/.sigma/config.toml` whose `claude` provider has a scratch `config_dir`, and `./attn settings set sigma_enabled true`; spawn a `shell` lead and a `--yolo` worker with `wsctl add-session`, prompt the worker to run a long foreground command, and send from the instance shell with `./attn agent msg --source-session <lead> <worker> --steer|--interrupt`. Codex's rollout shows a steer as a user message inside the running turn, and an interrupt as `turn_aborted` followed at once by a new turn that starts with the message; `attn session transcript` shows Sigma's. `agent peek` keeps `working` with the same `since` across an interrupt. Seed `s-77s6d3` holds both runs.
- **Proof.** In `$P`, keep each `./attn` command's output and exit code, `./attn agent peek inbox-a` after each send and `./attn agent peek inbox-b` after each ring, and `./attn agent msg-status <message> --session inbox-a --json`. Name each file for its way in, such as `inbox-seed-mailbox-peek.txt`.

## Contexts

- **Durability across restarts**: items, attempts and outstanding rings are the daemon's records. After a daemon restart, delivery resumes for every address with unread items once recovery finishes. A restart does not reset an item's attempts. A message sent during recovery is `queued until daemon recovery completes`.
- **Linux**: `attn agent msg`, `msg-status` and `inbox` work the same where the daemon and CLI run on Linux.
- **Outposts**: an item for an agent on an outpost whose host is unreachable waits, and the receipt's detail reads `queued: <agent> is on <host>, which is unreachable; it rings when <host> is back`.
- **Profiles**: a message reaches only sessions, members and seeds of the sender's profile. attn answers for a session or member in another profile as if it did not exist: `no session or crew member matches`. A seed of another profile is refused by name.
- **Performance and idle cost**: limits a sender can hit, each named in its refusal: 32 KiB per message, the same text to one address once per 10 seconds, 8 messages from one sender to one address per 30 seconds, and 50 unread peer messages per address. `attn agent inbox` returns 20 items by default and 50 with `--limit`. The rest wait for the next read.
- **Claude mod**: the mod changes how a message reaches Claude, not when attn sends it. A plain ring still waits for a prompt-ready session. During a turn's permission question the mod holds what it takes, and the terminal shows nothing until the question closes; a question outside a turn delivers nothing. In a turn a Stop hook keeps going, the mod gives the user's words back for typing, so during a permission question they wait for it to close: a ring rings again and an annotation stays in its panel. On an outpost the mod delivers too, and what it gives back reaches the home through a queue that waits for the home link.
- **Harnesses**: every harness gets the same rings and reads with the same verbs. Plugin harnesses get them through their driver. A shell never gets a ring: the receipt says the message waits there for `attn agent inbox`.
- **Compatibility across versions**: items written by an earlier version stay readable. The store's inbox and mailbox migrations carry them forward.
- **Flow**: with queue flow and quiet notifications on, a run a ring started opens no turn when it stops, unless the agent needs approval, attn cannot tell its state, or the ring carried a quick capture ([queue-flow.md](queue-flow.md)). With queue flow off, quiet notifications change nothing.

## Tests

- Wire: `internal/daemon/agent_msg_wire_test.go`, `internal/daemon/agent_mailbox_wire_test.go`, `internal/daemon/inbox_attempts_wire_test.go`, `internal/daemon/inbox_doorbell_wire_test.go` (one doorbell per session), `internal/daemon/garden_nudges_wire_test.go`, `internal/daemon/garden_bells_wire_test.go`, `internal/daemon/automation_bells_wire_test.go`, `internal/daemon/plugin_inbox_wire_test.go`.
- Wire, with a fake mod: `internal/daemon/claude_mod_wire_test.go`, `internal/daemon/agent_msg_turn_wire_test.go` (steer, interrupt and as-user).
- Stack: `cmd/attnd/agent_stack_test.go`, `cmd/attnd/mailbox_restart_stack_test.go`, `internal/daemon/conversation_drop_delivery_stack_test.go`.
- Stack, with the real mod in the real `claude` against a mock model API: `cmd/attnd/claude_mod_stack_test.go`, on the home and on an outpost. It skips when `claude` is not on `PATH`.
- Stack, with a fake mod on an outpost: `cmd/attnd/claude_mod_outpost_stack_test.go`.

## Gotchas

- Text typed through `wsctl input` counts as the user typing: attn types nothing into that terminal for 30 seconds after it. Type into the sender, not the recipient, and wait 30 seconds after any input to the recipient before expecting its ring.
- Typing with `--enter` starts the agent's turn, so the receipt for a send right after it reads `queued (target is not taking input right now — lands when it is running again; don't wait for a reply)`, not the typing receipt. Only unsubmitted text gives the typing receipt, and attn types the ring after that text 30 seconds later.
- The mock echoes a ring with its bracketed-paste markers, as `^[[200~📬 You have unread items …^[[201~`. The mock still matches the line. A real harness shows the text alone.
- The mock reads its inbox only because its fixture matches `unread items` in the 📬 line. A fixture without that turn leaves the item unread, and the next ring comes 5 minutes later.
- A ring lands only at a safe prompt. An agent that has not settled after launch gets `queued (target is not taking input right now ...)`. The ring follows when the agent settles, at no cost in attempts.
- After 3 unanswered rings attn stops ringing for an item and only the daemon log says so. A new item brings fresh attempts, and the ring for the new item covers the old items too.
- `attn agent inbox` never returns answers, quick captures or authorization changes: a ring types them. Reading an empty inbox after a ring is not a lost item.
- Claude mod: the daemon rings user input at any time and the 📬 line only at a safe prompt. While a turn runs, the mod holds any ring in the band, until a Stop hook refuses Claude's stop: from then until the turn ends, it gives back the user's words it holds and answers new ones `for_typing`, and attn types them. Drive it with `/goal <condition>` and a task that runs a tool, so Claude has a tool result to take typed text at. A 📬 ring that arrives just after the mod submits the user's held words waits in the band for that turn to end. `/clear` moves the terminal to a new session id, so look the id up by terminal before sending. A module that does not parse leaves the old module polling; to cut the mod off, save a valid module that does nothing. After an Esc, attn's own input waits for the user's next prompt or for `harness.StopHold` after the Esc, whichever comes first; at the end of the hold the doorbell's `inbox-stop-hold` timer rings again and attn types the input. A prompt queued before the Esc runs but does not end the hold. To queue one, run a long tool turn in the foreground through a script: Claude Code blocks a standalone `sleep` in Bash and moves it to the background, which takes the queued prompt into the running turn.
- Working but wrong: a receipt repeats its status, as in `queued: queued (seed has no reachable tender; waits for its next tender)` and `notified: notified inbox-b`. A `notified` receipt says the ring was placed, not that the agent read it. The proof is the 📬 line in that agent's terminal and `msg-status` reading `read`.
