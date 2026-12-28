# Inbox

The inbox delivers messages, seed updates, and quick captures to an agent or a mailbox (a crew member, the chief, or whoever tends a seed). A 📬 line (a ring) prompts the agent to read unread items with `attn agent inbox`, which prints each message as a 📨 line and each update as a 🔔 line. Repeated updates for one seed that say the same thing become one item. The user's own words, such as an answer to an ask, are typed straight into the conversation instead. An item stays unread until it is read, typed, withdrawn, or replaced.

- **People:** no control of its own.
  - People see the 📬 line and their typed words in the agent's terminal. In a chat, a ring appears as one "From …" line, and the chat shows nothing if the agent ends that run without a word. `attn session transcript <id>` shows that run whole.
  - **Settings → Attention queue** holds the "Quiet notifications in the queue" setting ([queue-flow.md](queue-flow.md)).
  - In their own shell, people run `attn agent msg --source-session <id>` to send as that session, and `attn agent inbox --session <id>` to read as that session.
- **Agents:** agents run `attn agent msg`, `attn agent msg-status`, and `attn agent inbox`. `attn skill --reference converse-and-observe` teaches them these commands.
- **Triggers:** attn sends a ring when a new item arrives, when an earlier ring ends unread (3 tries, 5 minutes apart), when a prompt becomes safe to type into, or when an agent run goes into overtime (past 20 minutes).
  - Items arrive from [asks](asks.md), [seeds](garden.md), [pull request watches](pull-requests.md), [quick captures](quick-capture.md), [authorization changes](delegation.md), [artifact comments](artifacts.md), surface answers, [crew](crew.md), and the [attention supervisor](queue-flow.md).
  - Mail for a crew member who is between sessions starts a session for that member. Mail that ends a seed's wait resumes the seed's closed tender when `garden.tender_resume` is on.

## Differs

- **Restart:** items, ring tries, and rings survive a restart. Both the 20-minute timer of an agent run and the 5-minute wait before attn types the user's words start over. A message sent while the daemon is recovering gets the receipt `queued until daemon recovery completes`.
- **Outposts:** each outpost runs its own timers for runs and rings. Mail for an agent on an unreachable outpost waits, and the receipt reports the wait.
- **Profiles:** a session or crew member in another profile reads as not found. A message to a seed in another profile is refused, and the refusal names that profile.
- **Harnesses:** Claude Code with its mod, shared Codex, and chats accept `--steer`, `--interrupt`, and overtime rings during a running turn. If a chat is running a compaction of its own, it queues a steer instead. Other agents receive steers, interrupts, and overtime rings after the turn ends. A shell is never rung.
- **Flow:** in attention queue flow with quiet notifications turned on, a run started by a ring opens no attention turn unless the agent needs approval, its state is unknown, or the ring carried a quick capture.
- **Limits:** each refusal names the limit hit: 32 KiB per message, the same text to one address at most once in 10 seconds, 8 messages from one sender to one address in 30 seconds, and 50 unread messages from agents per address.

## Traps

- `notified` means attn placed the ring, not that the agent read the item. Wait for `msg-status` to report `read` as proof.
- A ring waits until the agent's prompt is safe to type into. A message sent right after the agent received a prompt returns `queued (target is not taking input right now …)`, and the ring follows once the turn ends.
- Text sent with `wsctl input` counts as the user typing, so attn sends no ring for the next 30 seconds to an agent whose rings it types. Claude Code receives rings through its mod and does not wait.
- A delivery receipt repeats its status, as in `queued: queued (…)`. That repetition is intentional.
- If one agent's name matches the start of another session's id, the session id wins.
- After 3 unanswered rings, attn stops ringing for that item and records the pause only in the daemon log. When a new item arrives, attn rings again and covers the older unread items too.
- `attn agent inbox` never returns answers, quick captures, authorization changes, or `--as-user` messages, so an empty inbox after a ring does not mean an item was lost.
- The mock agent reads its inbox only when its fixture has a turn matching `unread items`. Because the mock accepts no steer and no overtime ring, its mail waits until the turn ends. In a typed session, the mock shows a ring between `^[[200~` and `^[[201~`, which a real harness does not.
- While Claude Code's mod is not connected, attn types nothing: the receipt says the mod is not connected, and attn refuses annotations.
- In Claude Code, a permission prompt inside a turn makes the mod hold items until the prompt closes. While a permission prompt is open outside a turn, attn delivers nothing.
- After the user presses Esc in Claude Code, attn holds its own input until the user's next prompt or until the time named in the receipt.
- Running `/clear` gives the terminal a new session id, so look up the id again before you send.

## By hand

The first three checks below need a real `claude` or `codex` in a scratch home, with a wrapper and a trusted work folder, as [agent-tools.md](agent-tools.md) describes. To get a long turn, prompt the agent to run a foreground script, because Claude Code moves a bare `sleep` to the background. Send a prompt's text and its Enter as two separate `wsctl input` calls: sent together in one call, a real `claude` can leave the text unsent.

- **Steer and interrupt:** have a Claude lead delegate a worker that runs a long command, then have the lead run `attn agent msg <worker> --steer "…"` and `--interrupt "…"`. For Codex, use a shell as the lead and start the worker with `--yolo`. The receipts begin with `steered:` and `interrupted:`, and `attn agent peek` keeps `working` with the same `since`.
  - In Claude's transcript, the steer appears as a `plugin_note` at the next tool call. The interrupt appears as a prompt with `origin` `kind` `plugin`, right after a tool result saying that the turn was ended to deliver the interrupt.
  - In Codex's rollout, the steer appears as a user message inside the turn, and the interrupt appears as `turn_aborted` followed by a new turn that starts with the message.
- **Overtime:** keep a worker in one turn for more than 20 minutes. `attn state explain <worker>` then shows the claim `overtime` with `cause=ran_long`. The receipt of a new message says the worker takes the message at its next step, and the transcript shows the 📬 line at the next tool call. A 📬 line that the mod already held stays held until the turn ends.
- **The user's words in a long Claude turn:** during the first minute of a turn that lasts more than 5 minutes, send `session_annotations_submit` with `wsctl request`. The request answers `delivered`, and the band above the prompt holds the words with "or types your words once the turn has run 5 min". Once the turn reaches 5 minutes, attn types those words, and the transcript records a `queued_command` with `origin` `kind` `human` at the next tool result. A Stop hook that refuses to stop, such as one caused by `/goal <condition>`, makes attn type the words too.
- **What Claude Code does with the mod:** run the real `claude` with a mock Anthropic API through a wrapper that exports `CLAUDE_CONFIG_DIR`, `ANTHROPIC_BASE_URL`, and `ANTHROPIC_API_KEY`. The screen shows "Prompt from the attn plugin", and the transcript row has `origin` with `kind` `plugin` and `name` `attn`, plus `"asUser": true` for the user's words. A typed ring has neither the screen notice nor those transcript fields. [Using the Claude mod](../../../../docs/guide/reference/using-claude-mod.md) describes the mod.
- **A mod that is not connected:** start Claude in a folder that its config does not trust. The mod connects after the trust question is answered, and a quick capture sent before then arrives with the plugin's `origin`. To disconnect a running mod, save a valid module that does nothing. Saving an invalid file leaves the old mod running.
- **A quick capture without the app:** this check needs no real agent. Write a token to `<data-dir>/browser-host-token`, then send `quick_capture_send` from a client of your own whose `native-app` hello carries that token as `browser_host_token`. `wsctl` sends no such token.
