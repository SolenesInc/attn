# Inbox

Messages, seed updates and quick captures addressed to an agent, or to a job: a crew member, the chief, or whoever tends a seed. A 📬 line (a ring) prompts the agent to read them with `attn agent inbox`, which prints a message as a 📨 line and an update as a 🔔 line. Updates of one seed that say the same become one item. The user's own words, such as an answer to an ask, are typed straight into the conversation instead. An item stays unread until it is read, typed, withdrawn or replaced.

- **People:** no control of its own.
  - They see the 📬 line and their typed words in the agent's terminal. A chat shows a ring as one "From …" line, and nothing when the agent ends that run without a word. `attn session transcript <id>` shows such a run whole.
  - **Settings → Attention queue** has "Quiet notifications in the queue" ([queue-flow.md](queue-flow.md)).
  - Their own shell: `attn agent msg --source-session <id>` sends as that session, and `attn agent inbox --session <id>` reads as it.
- **Agents:** `attn agent msg`, `attn agent msg-status` and `attn agent inbox`. `attn skill --reference converse-and-observe` teaches them.
- **Triggers:** a new item, a ring that ended unread (3 tries, 5 minutes apart), a prompt that became safe to type into, or overtime (a turn past 20 minutes).
  - Items come from [asks](asks.md), [seeds](garden.md), [pull request watches](pull-requests.md), [quick captures](quick-capture.md), [authorization changes](delegation.md), [artifact comments](artifacts.md), surface answers, [crew](crew.md) and the [attention supervisor](queue-flow.md).
  - Mail for a crew member between sessions starts a session. Mail that ends a seed's wait resumes its closed tender when `garden.tender_resume` is on.

## Differs

- **Restart:** items, tries and rings survive. A running turn's 20 minutes, and the 5 minutes before attn types the user's words, start again. A message sent while the daemon recovers reads `queued until daemon recovery completes`.
- **Outposts:** the outpost times its own runs and rings. Mail for an agent on an unreachable outpost waits, and the receipt says so.
- **Profiles:** a session or crew member of another profile reads as not found. A seed of another profile is refused by name.
- **Harnesses:** Claude Code with its mod, shared Codex and chats take `--steer`, `--interrupt` and overtime rings inside a running turn. A chat that runs a compaction of its own queues a steer. Other agents get them when the turn ends. A shell is never rung.
- **Flow:** in attention queue flow with quiet notifications on, a run that a ring started owes no turn, unless the agent needs approval, its state is unknown, or the ring carried a quick capture.
- **Limits, each named when refused:** 32 KiB a message, the same text to one address once in 10 seconds, 8 messages from one sender to one address in 30 seconds, 50 unread messages from agents per address.

## Traps

- `notified` means the ring was placed, not that the agent read it. The proof is `msg-status` saying `read`.
- A ring waits for a safe prompt. A send right after the agent got a prompt reads `queued (target is not taking input right now …)`, and the ring follows when the turn ends.
- Text typed with `wsctl input` counts as the user typing, so an agent that attn types into gets no ring for 30 seconds. Claude Code gets rings through its mod, which does not wait.
- A receipt repeats its status, as in `queued: queued (…)`. That is meant.
- An agent's name can be the start of another session's id, and then the id wins.
- After 3 unanswered rings attn goes quiet for that item, and only the daemon log says so. A new item rings again and covers the old ones.
- `attn agent inbox` never returns answers, quick captures, authorization changes or `--as-user` messages. An empty inbox after a ring is not a lost item.
- The mock agent reads its inbox only when its fixture has a turn for `unread items`. It takes no steer and no overtime ring, so its mail waits for the turn's end. A mock in a typed session shows a ring between `^[[200~` and `^[[201~`, which a real harness does not.
- While Claude Code's mod is not connected, attn types nothing: the receipt says the mod is not connected, and annotations are refused. A permission prompt inside a turn makes the mod hold items until it closes. One outside a turn delivers nothing.
- After Esc in Claude Code, attn's own input waits for the user's next prompt, or for the time that the receipt names. `/clear` gives the terminal a new session id, so look the id up again before you send.

## By hand

The first three need the real `claude` or `codex` in a scratch home, with a wrapper and a trusted work folder, as [agent-tools.md](agent-tools.md) says. For a long turn, prompt it to run a foreground script, because Claude Code moves a bare `sleep` to the background. Send a prompt's text and its Enter as two `wsctl input` calls: sent as one, a real `claude` can leave the text unsent.

- **Steer and interrupt:** have a Claude lead delegate a worker that runs a long command, then have the lead run `attn agent msg <worker> --steer "…"` and `--interrupt "…"`. For Codex, use a shell as the lead and a worker started with `--yolo`. The receipts start with `steered:` and `interrupted:`, and `attn agent peek` keeps `working` with the same `since`.
  - Claude's transcript has the steer as a `plugin_note` at the next tool call. It has the interrupt as a prompt with `origin` `kind` `plugin`, after a tool result that says the turn was ended to deliver it.
  - Codex's rollout has the steer as a user message inside the turn, and the interrupt as `turn_aborted` followed by a turn that starts with the message.
- **Overtime:** keep a worker in one turn for more than 20 minutes. `attn state explain <worker>` shows the claim `overtime` with `cause=ran_long`. The receipt of a new message says the worker takes it at its next step, and the transcript has the 📬 line at the next tool call. A 📬 line that the mod already held stays until the turn ends.
- **The user's words in a long Claude turn:** in the first minute of a turn that lasts more than 5, send `session_annotations_submit` with `wsctl request`, which answers `delivered`. The band above the prompt holds the words, with "or types your words once the turn has run 5 min". When the turn is 5 minutes old, attn types them, and the transcript has a `queued_command` with `origin` `kind` `human` at the next tool result. A Stop hook that refuses to stop, which `/goal <condition>` causes, makes attn type them too.
- **What Claude Code does with the mod:** use the real `claude` with a mock Anthropic API, through a wrapper that exports `CLAUDE_CONFIG_DIR`, `ANTHROPIC_BASE_URL` and `ANTHROPIC_API_KEY`. The screen shows "Prompt from the attn plugin", and the transcript row has `origin` with `kind` `plugin` and `name` `attn`, plus `"asUser": true` for the user's words. A typed ring has neither. [Using the Claude mod](../../../../docs/guide/reference/using-claude-mod.md) describes the mod.
- **A mod that is not connected:** start Claude in a folder that its config does not trust. The mod connects after the trust question is answered, and a capture sent before then arrives with the plugin's `origin`. To disconnect a running mod, save a valid module that does nothing. An invalid file leaves the old mod running.
- **A quick capture without the app:** needs no real agent. Write a token to `<data-dir>/browser-host-token` and send `quick_capture_send` from a client of your own whose `native-app` hello carries it as `browser_host_token`. `wsctl` sends no such token.
