# attnx

attnx is attn's own agent, a Rust program from SolenesInc/attnx. It runs in a
chat, behind `chat_agents_enabled` and `attnx_chat_enabled`. Rules for adding
claims: [Harness behavior](../harnesses.md). With `attnx_server_enabled` on, the
chats use [one server for each profile](#one-server-for-each-profile) instead of
an attnx of their own.

## Chat

Runs `attnx serve --stdio --session <file>`, one JSON object on each line of
stdin and stdout, protocol 1. Live turn measured: no.
The claims below were checked with the release build of the named commit
against scripted services of OpenAI and Anthropic, and
those of `[95e4ce1]` in attn against one of OpenAI.
For 0.1.7 `[c7e4c39]`, the source and the output of `models --all` and
`refresh` describe what changed.
For 0.1.13 `[d078fe0]`, the `skills` message was checked from source and with
the release binary in attn against a loopback OpenAI stand-in.

- **The program:** `attnx_chat_executable` or `ATTN_ATTNX_CHAT_EXECUTABLE`, else
  `attnx` on the `PATH`, else the one that attn downloaded. attn downloads the
  latest release of SolenesInc/attnx, which that repository's CI publishes with
  `attnx.json`: the version, the protocol, and the address and digest of each
  archive. attn pins no version. While chats run the downloaded one, attn looks
  for another latest release when the daemon starts and every six hours, and
  puts it in place. An open chat starts it with the next message that finds no
  run and no background command going. attn follows the latest release down too,
  so marking a bad release as a pre-release on GitHub takes it back. It passes
  over a release that speaks another protocol. `ATTN_ATTNX_LATEST_RELEASE`
  names another address for `attnx.json`.
- **The session file:** `chats/<session>/<agent session>.db` in the data
  folder, a SQLite database that attnx locks while it runs. attnx commits each
  step to it before it says so, except the text that still streams
  `[4009147]`.
- **After a crash:** attn starts attnx again with the last `position` it
  stored, and sends again each message that the model has not got. attnx
  counts one `request` once, asks the model again for an answer that broke
  off, and never runs an interrupted command again `[4009147]`. It says
  again each item after that position. The number at the start of an item's ID
  is higher than those of earlier runs `[e72328c]`, so attn passes over the
  items of a run whose end it has. attn then
  empties the words of the broken answer and writes the new ones as a new
  entry.
- **A lost session:** when the file does not hold the conversation or the
  position that attn opens, attnx sends `lost` and `refused` and exits with
  code 1 `[95e4ce1]`. attn says so in the chat, and the next message starts a
  new session.
- **Going back:** one session file holds several conversations. `open` with
  `fork` starts a new one that knows what came before the position `after`, and
  `opened` gives its number, which attn stores with the chat's config. The other
  conversation stays whole, so Bring back opens it again by its number. attn
  marks the `end` item of each run as a place to go back to. Before the first
  message there is no position, so going back to that one starts a new session.
  Opening a conversation stops the work of the others, also their commands in
  the background, and the model hears of those `[95e4ce1]`.
- **The summary of the turns that leave:** `askBeside` asks the model a question
  after all that the conversation holds, and `beside` brings the answer, or why
  there is none. attnx stores nothing of either, and refuses the tools that the
  model calls for it. `beside` has the `usage` of every call for it,
  which no `end` item counts, so attn adds it to the chat's usage `[5c311e9]`.
  An attnx that names no conversation cannot do it, so attn says that it needs
  an update.
- **An attnx that knows one conversation** `[0.1.7]` leaves `conversation` out
  of `opened` and `lost`, and opens the first one whatever attn names. attn then
  marks the end of none of its runs, so of its messages only the chat's first
  offers going back. Marks from a newer attnx stay in the chat. When a chat goes
  back, or goes on in another conversation than the first, attn ends that attnx
  before it gives it any words, returns the words, and says that attnx needs an
  update.
- **The ChatGPT sign-in:** `attnx sign-in` and `attnx sign-out` run in a
  terminal, as attn's sign-in for a chat harness does, and `attnx account` says
  who is signed in. attnx keeps the sign-in in `~/.config/attnx/chatgpt.json`
  for each attnx of the person on that machine, and renews it itself
  `[dbaeb7b]`. attn never reads that file, and an outpost needs a sign-in of its
  own. While someone is signed in, OpenAI's models run on the ChatGPT account alone.
  `attnx.openai_key` stays unused, also once OpenAI has ended the sign-in or the
  account has reached its limit `[dbaeb7b]`.
- **The keys:** `attnx.openai_key`, `attnx.anthropic_key` and
  `attnx.opencode_key` live at the home. Even without Attnx installed, the
  home checks a new key with the provider's list of models before saving it.
  A 401 refuses the key, unless OpenAI says `Missing scopes`: attn saves
  that key and says it may not list models. OpenCode lists models without a
  key, so attn also asks for Go usage. A 403 with `EntitlementError` there
  means the key works without Go. Only a model call can say whether the
  balance covers an answer. Removing a key needs no check.
- **What runs with a key:** attn passes `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`
  and `OPENCODE_API_KEY` from its settings, never from the shell. It also
  strips the shell's provider addresses. An outpost asks the home for the
  keys at each start and never stores them. Attnx strips the keys and
  `ATTNX_MCP_SERVERS` from the environment of commands and MCP servers it
  starts `[c7e4c39]`. Another process of the same user can still read them
  from Attnx itself.
- **Connections:** `attn connections` lists the payer and state on each
  machine, without the account name. An open chat takes changed credentials
  on a new process after the run and its background commands end. A
  `signedOut` end distinguishes a refused key (`failure.kind: keyRefused`)
  from an ended ChatGPT sign-in `[c7e4c39]`. attn remembers a refusal in
  memory until the key changes or a refresh succeeds for that provider.
  For OpenCode the usage answer decides, not the list. A refusal from an
  older process cannot block a new key. attn never falls back from the
  ChatGPT sign-in to a key. For a key, `chat_providers` gives the time of acceptance
  or first refusal in `since` (RFC 3339). A refresh keeps that time unless
  the state changes. After a daemon restart, attn omits `since` until it
  observes a change.
- **Tools:** `read`, `write`, `edit` and `bash`, `stop`, which ends a command
  in the background `[73f237f]`, `codemode`, which runs a program that calls the
  others `[283cc66]`, and those of the MCP servers in
  `ATTNX_MCP_SERVERS`, named `mcp__<server>__<tool>`. attn passes its own
  server there because its host journals stdin. A server that does not work
  delays each start by up to 30 seconds and is a `problem` `[4009147]`, which
  the chat shows once until it changes.
- **Approvals:** attnx runs the tools in `freeTools` and asks about every
  other call. Accept edits frees the three file tools, `stop`, `codemode` and
  attn's approved tools. A call that a program makes is asked about as any other
  `[283cc66]`, and the chat shows it under the program's row. YOLO frees `*`.
  attnx has no mode in which a model decides.
- **Commands in the background:** a call of `bash` with `background` is done at
  once, and its command goes on. When it ends the model hears of it, in the run
  that goes on or in one that attnx starts by itself. When the run that goes on
  is stopped or fails first, the model hears of it with the next message
  `[73f237f]`. A stop leaves the commands running. attn shows them as the chat's
  background work, and keeps the same attnx for as long as there are any, also
  when the chat is idle or attn's tools change. When a background command ends
  with no run open, attn adds a notice in the chat; commands that end during a
  run add no notice. Background commands end with attnx `[73f237f]`. Whenever
  attnx exits while commands are running, attn adds an interrupted notice for
  each, whether a run was open or not; when attnx dies, attn starts it again at
  once, and the model hears that they were interrupted.
- **A run that attnx starts by itself** says nothing until the model answers, so
  attn begins it in the log with an entry without words. A message sent as it
  starts waits in attnx, so that the next `end` is not of its run `[73f237f]`.
  When that run ends well, attnx goes on with the message, and attn leaves the
  chat's run open. After a run that failed, attnx answers the message only once
  another comes `[73f237f]`.
- **Steering:** a steer joins the run once the tools that run now have
  returned. A stop answers each message that the model has not read with
  `unanswered`, and a run that fails leaves them waiting in attnx until attn
  withdraws them `[4009147]`. attn sends each again, unless the person's Stop
  took it back. Each time it goes under a new `request`, because attnx never
  takes one `request` twice `[4009147]`.
- **Models and efforts:** `attnx models --all` reads the local catalog
  without a key or network request. Plain `models` omits OpenCode. Attnx
  lists the ChatGPT account's models while signed in. OpenCode uses one key:
  `opencode-go/` names OpenCode Go and `opencode/` the balance `[c7e4c39]`.
  One model can appear under both. The full model ID distinguishes the
  two, even when Attnx gives them the same display name `[c7e4c39]`.
  attn marks models without a connection as unsupported. It never fills in a
  missing model or sends the words to a different one. A known Go limit
  blocks only Go, until reset or until the person closes the warning.
  Only a limit in force reads as 100%: if OpenCode rounds usage up to 100%
  but still says `ok`, attn shows 99%.
- **What the balance paid:** an `opencode-go/` call can charge the balance.
  `modelCalled` gives the `payer` and, when known, the `cost` in US dollars
  `[cafde11]`. If the balance paid anything, attn shows the total in one note
  at the end of the run, even after a daemon restart. Calls outside a run
  do not count, and a summary beside a run can end after it `[58b8e0b]`.
  Attnx does not distinguish an `askBeside` call that finishes during a run
  from the run's own calls `[cafde11]`.
- **Refresh:** `attnx refresh` replaces each provider's list independently.
  A failure keeps that provider's last list. Another version of Attnx ignores
  the old catalog `[c7e4c39]`, so attn refreshes with the keys after an
  update. It also refreshes at daemon startup, after a connection changes
  and every twelve hours. These run in the background. A change during a
  refresh brings another refresh when the first ends.
  `renew` on `harness_models` and `renew_models` on `agent_catalog` answer
  first and then refresh. `harness_models_changed` tells the app to read again.
- **Compaction:** `compactAt` in the same list gives the threshold for
  the context meter. Attnx replaces the older part of the chat with a
  summary before a request above that threshold or when the provider says
  a request is too long `[c7e4c39]`. It writes the summary beside the run, which
  no item shows, from 60,000 tokens before the threshold on, or from three
  quarters of it when that is later. The summary takes its place at the
  threshold, so its item comes already ended, unless the run has to wait for the
  rest. A stop during that wait ends the item as `aborted`. When attnx ends
  before the summary does, it writes it again at the next start `[58b8e0b]`.
  The `compact` command does this in a run of its
  own, which ends as `compacted`, as `nothingToCompact`, or as any run that fails
  or is stopped `[e72328c]`. A steer that comes while a run compacts joins it
  after the next round of tools, or else gets a run of its own. attn holds one
  back until a `/compact` is over.
- **Instructions and skills:** attnx reads `~/.agents/AGENTS.md`, or else
  `~/.claude/CLAUDE.md`, then `AGENTS.md`, or else `CLAUDE.md`, in each folder
  from the one with `.git` down to the chat's. It discovers skills from
  `.agents/skills` in those same folders, where the closest folder wins, and in
  `~/.agents/skills`. The model reads one when it fits or when the person names
  it. attnx looks again before each model call and tells the model what changed
  `[d981d2b]`. On protocol 1, attnx also sends an additive `skills` message with
  each skill's `name` and optional `description` right after `opened`, and again
  after `configure` or a run's `end` when the list changes `[d078fe0]`. That
  list shares the same discovery and includes `disable-model-invocation: true`
  skills so the person can invoke them by `/name`. attn trims each name, strips
  any leading `/`, skips empty names, and records the skills as slash commands
  with `kind: "skill"`. An empty `skills` list clears earlier skills, and older
  attnx builds that send no `skills` message leave the list empty.

## One server for each profile

With `attnx_server_enabled` on, attn runs `attnx serve --socket <socket>
--session <database>`, protocol 2, once for each profile on each machine. All
claims here are of `[e9f35d7]`, which no release has yet. The tests build it
with `scripts/lib/pinned-attnx.sh`. Live turn measured: no. Settings does not
offer the setting, and with an older attnx the chats say to update it or to turn
the setting off.

- **What it serves:** the attnx chats of the profile, over one connection. The
  chats of bots and routines keep an attnx of their own, because the server
  offers the same tools to every chat.
- **Its files:** `chat-databases/<profile>/attnx.db` in the data folder, and a
  socket in a private folder under `/tmp`. The terminal
  `attnx-server-<profile>` holds the process, so it outlives attn.
- **Its life:** it starts with the first message, and attn stops it once nothing
  has run for 15 minutes. attn puts another attnx in place only while nothing
  runs. New keys, models and tools reach it at once, without a restart.
- **After a crash:** attn starts it again and goes on with every chat from the
  last `position`. attn stops the run of each chat that was at work and stored
  nothing while the server ended 11 times in a row. Chats that stored an entry in
  between go on. attn ends a server that gives no answer within 10 seconds, and
  starts another.
- **Its configuration:** an attn that cannot read the keys, as on an outpost
  whose home is away, connects to a running server without them. The server
  keeps those it has until attn can send them.
- **Closing a chat** stops its run. Its background commands go on, and attnx may
  start a run by itself when one ends.
- **Words that nobody has read** go back to the message box only after attnx has
  accepted the stop, or no longer has the conversation. attn replaces a server
  that does not answer the stop within 10 seconds, but not one that refuses it.
  Until a stop is accepted, the words stay with the chat and the chat says why.
- **A damaged database** (exit code 10) is set aside beside the new one as
  `attnx.db.corrupt-<time>`, and each chat goes on from attn's own log. One that a
  newer attnx wrote (exit code 11) stays as it is, and the chats say to update
  Attnx.
- **Turning the setting on or off** moves a chat over with the next message that
  starts its agent. The chat goes on from attn's own log.
- **Deleting a profile** stops its server on the home and on each outpost, and
  then removes its folder. attn goes on with an unfinished removal when it starts.
