# Inbox

Messages, seed updates, and quick captures addressed to an agent session or a
mailbox (a crew member, the chief, or a seed's tender). A ring prompts the agent
to read unread items: attn types the user's own words directly into the
conversation and delivers a 📬 line for other items, which the agent reads with
`attn agent inbox`. Items stay unread until read, typed, withdrawn, or replaced.
See [agent-state.md](agent-state.md) for `attn agent peek` and
[queue-flow.md](queue-flow.md) for how a ring's run interacts with the attention
queue. `internal/inbox/` and `rust/attnd/agents/src/inbox_delivery.rs` own delivery.

## Sub-features

- `peer-message`: one agent sends another a message and gets a receipt at once.
- `peer-turn`: steer a working agent at its next step, interrupt its running turn, or send text in the user's voice on supported harnesses.
- `msg-status`: check whether a sent message is queued, notified, or read, how a running turn took it, and whether it went in the user's voice.
- `inbox-read`: read unread items oldest first, or re-read a rung peer message by id.
- `mailbox`: address a crew member, the chief, or a seed so items follow whichever session holds that job.
- `ring`: prompt a session for unread mail across its mailboxes, typing user-voice items directly and collapsing duplicate seed updates into one item.
- `overtime`: deliver waiting mail into the running turn at its next step once a long turn enters overtime on supported harnesses.
- `inbox-guidance`: instructions attn gives agents about sending messages, reading unread items, and handling rings.
- `claude-mod-delivery`: deliver rings, annotations, and user-voice input to Claude Code through its mod, holding them for turn end or typing user words during long runs.

## How to get to it

### People

- No control of its own opens the inbox. People see a ring as the 📬 line in the agent's terminal, and the typed text of their own answers and quick captures there. A chat shows a ring as one "From …" line, and nothing at all while the agent has said nothing or when it ends the run without a word ([harnesses.md](harnesses.md)). `./attn session transcript <id>` shows such a run whole.
- **Settings → Attention queue**: "Quiet notifications in the queue" keeps a ring's run out of the attention queue ([queue-flow.md](queue-flow.md)).
- Items people send enter through other features: answers to asks ([asks.md](asks.md)), quick captures ([quick-capture.md](quick-capture.md)), and seed authorization changes ([delegation.md](delegation.md)).
- Their own shell: `attn agent msg <target> "text" --source-session <id>` sends as that session, and `attn agent inbox --session <id>` reads as it.

### Agents

- `attn agent` (`cli/attn/src/commands/agent/`, `internal/catalog/content/agent.yaml`, `rust/attnd/agents/src/commands_agent.rs`; each verb is also the MCP tool `agent_<verb>`):
  - `msg <session-or-member-or-seed> "text"` (`--source-session`, `--steer`, `--interrupt`, `--as-user`, `--profile`, `--json`)
  - `msg-status <message-id>` (`--session`, `--json`)
  - `inbox [message-id]` (`--limit`, `--session`, `--json`)
- Prompts & references:
  - Ring notice (`internal/prompts/content/session/inbox-notification.md`, `inbox-notification-tools.md`) quiet-run note (`session/inbox-quiet.md`), and the note that wraps a ring into a bot chat (`session/inbox-note.md`).
  - Inbox output templates (`session/inbox-item.md`, `inbox-more.md`, `inbox-empty.md`, `peer-message.md`, `peer-message-steer.md`, `peer-message-interrupt.md`, `peer-reply.md`, `peer-reply-tools.md`, `inbox-phone-silent.md`).
  - Guidance: `attn skill --reference converse-and-observe` (`internal/prompts/content/skills/attn/references/converse-and-observe.md`) and [using-claude-mod](../../../../docs/guide/reference/using-claude-mod.md).

### Triggers

- Item arrival, an ended ring, a safe prompt, or overtime rings the session reading the address, retrying up to 3 attempts 5 minutes apart (`rust/attnd/agents/src/inbox_delivery.rs`).
- Mail for a crew member between sessions starts a session first ([crew.md](crew.md)).
- Seed mail that ends a seed's wait resumes a closed session tender first when `garden.tender_resume` is on ([garden.md](garden.md) `seed-wait`); other seed updates wait in the seed's mailbox.
- Seed updates ([garden.md](garden.md)), PR watch updates ([pull-requests.md](pull-requests.md)), answers ([asks.md](asks.md)), quick captures ([quick-capture.md](quick-capture.md)), authorization changes ([delegation.md](delegation.md)), artifact comments ([artifacts.md](artifacts.md)), surface answers, crew notices ([crew.md](crew.md)), and attention supervisor notices ([queue-flow.md](queue-flow.md)) arrive through this inbox.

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
- Before each send to inbox-b, wait until the `state:` line of `./attn agent peek inbox-b` does not read `working`, because a turn still running holds the ring back.

- **Message an agent.** Run `wsctl input --id <a> --text "tell inbox-b" --enter`. `./attn agent peek inbox-a` shows the receipt `notified: notified inbox-b (id <message>)`. The ring reaches inbox-b through its mod as the 📬 line, and inbox-b reads its inbox: `./attn agent peek inbox-b` shows `📨 from inbox-a: hello from the sender` and the note that the message is from another agent, not the user.
- **The sender checks.** Re-read `./attn agent msg-status <message> --session inbox-a` until it prints `read: message <message> to session inbox-b`. Until inbox-b runs `attn agent inbox`, the command prints `notified`. Once inbox-a has settled, run `wsctl input --id <a> --text "status <message>" --enter`: peek on inbox-a shows the same `read:` line, asked as the agent.
- **Read again and read empty.** `./attn agent inbox <message> --session inbox-b` prints the same 📨 message again. `./attn agent inbox --session inbox-b` prints `inbox empty`, and with `--json` an empty `items` list and `remaining: 0`.
- **From the person's shell.** Run `./attn agent msg inbox-b "from the shell"`. It exits 2 with `no sender: this shell is not an attn session, so pass --source-session <id>`. Run `./attn agent msg inbox-b "from the shell" --source-session inbox-a`: the receipt says `notified`, and peek on inbox-b shows the 📨 line with that text.
- **By name.** Run `wsctl add-session --cwd /tmp --agent shell --label review-desk --id k1` and `--label Twin --id k2`, then `--label twin --id k3`. Ids that start with the name would match as an id prefix first. `./attn agent msg Review-Desk "by name" --source-session inbox-a` prints `queued` for `k1`. `./attn agent msg twin "x" --source-session inbox-a` exits 1 with `"twin" names 2 live sessions:` and both ids. `./attn agent msg review-desk "x" --source-session inbox-b` works, and `--source-session review-desk` exits 1, because a name never says who the caller is.
- **Refusals.** Run `./attn agent msg inbox-b "from the shell" --source-session inbox-a` again within 10 seconds: it prints `refused: you already sent that exact text to this session within the last 10s; say something new, or wait for a reply` and exits 1. `./attn agent msg inbox-a "me" --source-session inbox-a` prints `refused: that is this session; a message to yourself is not a conversation` and exits 1.
- **A seed's mailbox.** Plant a seed: `./attn seed plant "Inbox drive"` prints `<seed>  <slug>  Inbox drive`. Run `wsctl input --id <a> --text "tell <seed>" --enter`: peek on inbox-a shows `queued: queued (seed has no reachable tender; waits for its next tender)`. Run `wsctl input --id <b> --text "tend <seed>" --enter`. Once that turn ends, peek on inbox-b shows the 📬 line and the 📨 line from inbox-a: the item followed the seed to its new tender.
- **Typing does not hold a Claude's ring.** Type into inbox-b without submitting: `wsctl input --id <b> --text "hold on"`, then at once `./attn agent msg inbox-b "after typing" --source-session inbox-a`. The receipt is `notified`, and peek on inbox-b shows the 📬 line after `hold on` on the same prompt, then the 📨 line: the ring goes through the mod, which does not wait for the user to stop typing. A typed session holds a ring for 30 seconds after a keystroke, with the receipt `queued (the user typed in the target moments ago; lands once they have stopped typing for a while)`.
- **Read a few at a time.** Start a shell, which attn never rings, so nothing reads its items: `wsctl add-session --cwd /tmp --agent shell --label mail-shell --id mail-shell`. Run `./attn agent msg mail-shell "first" --source-session inbox-b --json`: the JSON has `status` `queued` and a `message_id`. Send `"second"` the same way without `--json`. `./attn agent inbox --session mail-shell --limit 1` prints the first 📨 item, then a line starting `1 more unread`. Every read marks what it returns as read, so `./attn agent inbox --session mail-shell --limit 1 --json` returns `second` in `items` with `remaining: 0`, and a plain `./attn agent inbox --session mail-shell` prints `inbox empty`.
- **Through the Claude mod.** The baseline mock agent plays only the mod's exchange with the daemon: it holds what arrives during a turn and submits it as the next prompt when the turn ends, and gives the user's words back for typing when the daemon says the turn has run 5 minutes. What Claude Code itself does with the mod needs the real `claude` and a mock Anthropic API. `./scripts/test-go.sh --packages -run TestAgentMessageReachesRealClaudeThroughTheMod ./cmd/attnd` drives an idle delivery end to end: real `claude` with the embedded mod, an isolated `CLAUDE_CONFIG_DIR` that trusts the work folder, and `attn agent msg`. Claude's transcript row tells the paths apart: a ring handed to the mod has `origin` with `kind` `plugin` and `name` `attn`, plus `"asUser": true` when it carries the user's words, and a typed ring has neither. For messages held during a turn, Esc, permission questions and reloads, drive a non-production instance the way the test does. Start it with `ATTN_CLAUDE_EXECUTABLE` naming a wrapper that exports `CLAUDE_CONFIG_DIR`, `ANTHROPIC_BASE_URL` and `ANTHROPIC_API_KEY` and runs `claude`, built as [agent-tools.md](agent-tools.md)'s preconditions build theirs, launch with `wsctl add-session`, send with `session_annotations_submit` through `wsctl request`, and read the result on the screen: a delivery through the mod shows "Prompt from the attn plugin", and a message sent while Claude works waits in the band above the prompt with "attn sends this when the turn ends" until the turn ends. While the band holds the user's words, that line ends ", or types your words once the turn has run 5 min". A typed delivery shows neither. A Quick Capture needs the authenticated app; on a daemon-only instance write a token to `<data-dir>/browser-host-token` and send `quick_capture_send` with it as `browser_host_token` in a `native-app` hello, from a client of your own, because `wsctl` sends no such token. To drive a session whose mod is not connected, launch Claude in a folder its config does not trust: the mod first polls after the trust question is answered. A capture sent before then leaves the question's screen unchanged, and arrives with the plugin `origin` once you answer with Down and Enter.
- **Steer and interrupt.** Needs the real `claude` and `codex`. On a daemon-only instance, give `claude` and `codex` signed-in scratch homes and wrappers as [agent-tools.md](agent-tools.md)'s preconditions do, trusting the work folders you use here. Start a lead with `wsctl add-session --agent claude`, have it `attn delegate` a worker whose brief runs a long `sleep`, and have the lead run `attn agent msg <worker> --steer "…"` and `--interrupt "…"`. The receipts read `steered: …` and `interrupted: …`; the worker's transcript holds the steer as a `plugin_note` attachment at its next tool call, and the interrupt as a prompt with `origin` `kind` `plugin` right after a tool result that says the turn was ended to deliver it. `--as-user` gives `"asUser": true` and the bare text. For Codex, spawn a `shell` lead and a `--yolo` worker with `wsctl add-session`, prompt the worker to run a long foreground command, and send from the instance shell with `./attn agent msg --source-session <lead> <worker> --steer|--interrupt`. Codex's rollout shows a steer as a user message inside the running turn, and an interrupt as `turn_aborted` followed at once by a new turn that starts with the message. `agent peek` keeps `working` with the same `since` across an interrupt.
- **Overtime.** No setting shortens the 20 minutes, so a live drive keeps the recipient in one turn for that long. Set up a lead and a worker as **Steer and interrupt** does, with a foreground command that runs for 25 minutes. After 20 minutes, `./attn state explain <worker>` shows a `run` row with the claim `overtime` and `cause=ran_long`, and the daemon log has `state trace: … source=run claim=overtime`. `./attn agent msg <worker> "text" --source-session <lead>` then prints `notified: notified <worker>; it takes the message at its next step, because its run is in overtime`, and the worker's transcript holds the 📬 line at its next tool call. The baseline mock agent takes no steer, because its mod holds every 📬 line until the turn ends: it shows the `state explain` row and the log line, and its mail still waits for the turn's end.
- **The user's words in a long Claude turn.** No setting shortens the 5 minutes, so a live drive keeps a real `claude` in one turn for longer. Give `claude` a scratch home, a wrapper and a trusted work folder as [agent-tools.md](agent-tools.md)'s preconditions do. Put a script in the work folder that sleeps 50 seconds and prints the time, and allow it with `Bash(./tick.sh)` under `permissions.allow` in the scratch home's `settings.json`. Start the session with `wsctl add-session --agent claude`, and prompt it to run the script ten times, one foreground call at a time. Send the prompt's text and its Enter as two `wsctl input` calls: sent as one, a real `claude` left the text in its prompt unsent. In the turn's first minute, run `wsctl request --json '{"cmd":"session_annotations_submit","request_id":"a1","session_id":"<id>","text":"…"}' --event session_annotations_submit_result`. The reply reads `delivered`, and peek shows the annotation in the band over "attn sends this when the turn ends, or types your words once the turn has run 5 min". Five minutes after the turn's start, the daemon log has `claude mod: users_words_grace=5m0s; the turn in terminal … ran past it`, and Claude's transcript holds the annotation as a `queued_command` attachment with `origin` `kind` `human` at the next tool result. An annotation sent after that shows at once under "Queued · ctrl+enter to send now" and gets the same row at the next tool result.
- **Proof.** In `$P`, keep each `./attn` command's output and exit code, `./attn agent peek inbox-a` after each send and `./attn agent peek inbox-b` after each ring, and `./attn agent msg-status <message> --session inbox-a --json`. Name each file for its way in, such as `inbox-seed-mailbox-peek.txt`.

## Contexts

- **Durability across restarts**: items, attempts, and outstanding rings persist across daemon restarts; delivery resumes after recovery without resetting attempts. A restart ends overtime (a working run counts 20 minutes again). Messages sent during recovery reply `queued until daemon recovery completes`.
- **Linux**: `attn agent msg`, `msg-status`, and `inbox` work the same on Linux.
- **Outposts**: the outpost times runs and steers overtime rings locally. Mail for an agent on an unreachable outpost waits with `queued: <agent> is on <host>, which is unreachable; it rings when <host> is back`.
- **Profiles**: messages only reach sessions, crew members, and seeds in the sender's profile. Cross-profile sessions or members reply `no session or crew member matches`; cross-profile seeds are refused by name.
- **Performance and idle cost**: sender limits (each named on refusal) are 32 KiB per message, duplicate text to one address once per 10 s, 8 messages per sender-address pair per 30 s, and 50 unread peer messages per address. `attn agent inbox` returns 20 items by default and up to 50 with `--limit`.
- **Claude mod**: plain rings still wait for a safe prompt or overtime. During a permission prompt inside a turn the mod holds items until the prompt closes; a permission prompt outside a turn delivers nothing. After a 5-minute grace period or a refused Stop hook, the mod hands back user-voice input for typing once any permission prompt closes. While disconnected, attn types nothing: `attn agent msg` returns `queued (the Claude Code mod in <name> is not connected; lands once it connects)` and annotations are refused.
- **Harnesses**: every harness receives rings and reads via the same verbs. Claude with the mod, shared Codex and chats take `--steer`, `--interrupt`, and overtime 📬 lines into a running turn, except a chat that runs a compaction of its own (`/compact` or an idle one), which queues a steer; typed sessions and plugin adapters queue them for turn end. Shells never receive rings.
- **Compatibility across versions**: items saved by an earlier version stay readable.
- **Flow**: in attention queue flow with quiet notifications on, a ring's run opens no turn on stop unless the agent needs approval, its state is unknown, or the ring carried a quick capture ([queue-flow.md](queue-flow.md)). Quiet notifications have no effect in desktop flow.

## Tests

- Wire: `internal/daemon/agent_msg_wire_test.go`, `internal/daemon/agent_mailbox_wire_test.go`, `internal/daemon/inbox_attempts_wire_test.go`, `internal/daemon/inbox_doorbell_wire_test.go`, `internal/daemon/garden_nudges_wire_test.go`, `internal/daemon/garden_bells_wire_test.go`, `internal/daemon/plugin_inbox_wire_test.go`, `internal/daemon/claude_mod_wire_test.go`, `internal/daemon/claude_mod_unconnected_wire_test.go`, `internal/daemon/claude_grace_wire_test.go`, `internal/daemon/agent_msg_turn_wire_test.go`, `internal/daemon/overtime_wire_test.go`.
- Stack: `cmd/attnd/mailbox_restart_stack_test.go`, `cmd/attnd/overtime_stack_test.go`, `cmd/attnd/claude_mod_stack_test.go`, `cmd/attnd/claude_grace_stack_test.go`, `cmd/attnd/claude_mod_outpost_stack_test.go`.

## Gotchas

- Text typed through `wsctl input` counts as the user typing: attn types nothing into that terminal for 30 seconds after it. In a typed session, type into the sender, not the recipient, and wait 30 seconds after any input to the recipient before expecting its ring. A mock Claude's ring does not wait ([README](README.md#sessions-and-the-mock-agent)).
- Typing with `--enter` starts the agent's turn, so the receipt for a send right after it reads `queued (target is not taking input right now — lands when it is running again; don't wait for a reply)`, and the ring follows when the turn ends.
- A mock Claude shows a ring's text alone, after any text typed and not submitted on the same prompt. A mock in a typed session echoes the ring with its bracketed-paste markers, as `^[[200~📬 You have unread items …^[[201~`, and still matches the line. A real harness shows the text alone.
- The mock reads its inbox only because its fixture matches `unread items` in the 📬 line. A fixture without that turn leaves the item unread, and the next ring comes 5 minutes later.
- A ring lands only at a safe prompt. An agent that has not settled after launch gets `queued (target is not taking input right now ...)`. The ring follows when the agent settles, at no cost in attempts.
- After 3 unanswered rings attn stops ringing for an item and only the daemon log says so. A new item brings fresh attempts, and the ring for the new item covers the old items too.
- `attn agent inbox` never returns answers, quick captures, authorization changes, or messages sent `--as-user`: a ring types them. Reading an empty inbox after a ring is not a lost item.
- Claude mod: during a turn the mod holds rings in the band until turn end, except user-voice words after 5 minutes (counted from turn start, and reset on daemon restart) or after a Stop hook refusal (drive with `/goal <condition>` and a tool-calling task), which attn types for Claude to take at its next tool call. In overtime, a new 📬 line steers at the next tool call, while an already-held 📬 line stays in the band until turn end. `/clear` moves the terminal to a new session id, so look up the id by terminal before sending. An invalid mod file leaves the old mod polling; save a valid no-op module to disconnect it. After an Esc, attn's own input waits for the user's next prompt or the stop-hold timeout (a prompt queued before Esc runs without ending the hold). To queue a prompt, run a foreground script rather than standalone `sleep` in Bash, which Claude Code moves to the background.
- Working but wrong: a receipt repeats its status, as in `queued: queued (seed has no reachable tender; waits for its next tender)` and `notified: notified inbox-b`. A `notified` receipt says the ring was placed, not that the agent read it. The proof is the 📬 line in that agent's terminal and `msg-status` reading `read`.
