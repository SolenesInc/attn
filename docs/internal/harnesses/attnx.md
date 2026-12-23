# attnx

attnx is attn's own agent, a Rust program from SolenesInc/attnx. It runs in a
chat, behind `chat_agents_enabled` and `attnx_chat_enabled`. Rules for adding
claims: [Harness behavior](../harnesses.md).

## Chat

Runs `attnx serve --stdio --session <file>`, one JSON object on each line of
stdin and stdout, protocol 1. Live turn measured: no.
The claims below were checked with the release build of the named commit
against scripted services of OpenAI and Anthropic on 2026-12-22 and 23.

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
- **A lost session:** when the file does not hold the position, attnx sends
  `lost` and `refused` and exits with code 1 `[4009147]`. attn says so in the
  chat, and the next message starts a new session.
- **The ChatGPT sign-in:** `attnx sign-in` and `attnx sign-out` run in a
  terminal, as attn's sign-in for a chat harness does, and `attnx account` says
  who is signed in. attnx keeps the sign-in in `~/.config/attnx/chatgpt.json`
  for each attnx of the person on that machine, and renews it itself
  `[dbaeb7b]`. attn never reads that file, and an outpost needs a sign-in of its
  own. While someone is signed in, OpenAI's models run on the ChatGPT plan alone.
  `attnx.openai_key` stays unused, also once OpenAI has ended the sign-in or the
  plan has reached its limit `[dbaeb7b]`.
- **A run that ends as `signedOut`:** the provider does not know who asks,
  because the sign-in ended, or the key was refused or is missing `[dbaeb7b]`.
  The chat offers the sign-in only while no key is set and nobody is signed in,
  because attn does not remember that a key was refused.
- **The keys:** `OPENAI_API_KEY` from `attnx.openai_key` and
  `ANTHROPIC_API_KEY` from `attnx.anthropic_key`. A sign-in or one key is
  enough `[dbaeb7b]`, and
  attn never passes on one that only the person's shell has, nor the shell's
  `OPENAI_BASE_URL` and `ANTHROPIC_BASE_URL`, which would send the key to
  another host. attnx removes the keys and `ATTNX_MCP_SERVERS` from the
  environment of its commands and of the MCP servers that it starts
  `[5c1a765]`. A command can still read a key from attnx's own process, as any
  program of the same user can. An outpost reads the keys from the home each
  time it starts attnx, and stores them nowhere.
  attn stops attnx after a run that ended as `signedOut` or because the model
  failed, so the next run starts with the keys that are set then. When a chat
  moves to a model whose provider could not answer when its attnx started, attn
  starts attnx again with the next message.
  It does neither while a command runs in the background. Then a model without a
  key fails with what is missing, and a key that was refused stays in use, also
  after the command has ended, until attn stops that attnx for another reason.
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
  when the chat is idle or attn's tools change. They end with attnx
  `[73f237f]`. When attnx dies, attn starts it again at once, and the model
  hears that they were interrupted.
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
- **Models and efforts:** `attnx models` prints both without a key, from the
  documentation of OpenAI and Anthropic, because OpenAI's API lists only ids
  `[5c1a765]`. While someone is signed in with ChatGPT, OpenAI's are those that
  the account may use, as OpenAI listed them at the last renewal `[dbaeb7b]`. A
  chat that names no model runs the first one of a provider that has a key or a
  sign-in, also one that has ended, OpenAI before Anthropic `[dbaeb7b]`. A refusal by one of Anthropic's
  safety classifiers fails the run, and attnx asks no other model instead
  `[5c1a765]`.
- **Compaction:** before a request of more than `compactAt` tokens, which
  `attnx models` gives for each model (272,000 for GPT on a key, nine tenths of
  the window for a model of a ChatGPT account, 100,000 for Claude Haiku and
  872,000 for the other Claude models `[dbaeb7b]`), or when the provider
  says that a request is too long, a summary takes the place of the older part
  of the chat and about 20,000 tokens stay. `chatdef` repeats these
  numbers for the chat's context meter. The `compact` command does this in a run of its
  own, which ends as `compacted`, as `nothingToCompact`, or as any run that fails
  or is stopped `[e72328c]`. A steer that comes while a run compacts joins it
  after the next round of tools, or else gets a run of its own. attn holds one
  back until a `/compact` is over.
- **Instructions and skills:** attnx reads `~/.agents/AGENTS.md`, or else
  `~/.claude/CLAUDE.md`, then `AGENTS.md`, or else `CLAUDE.md`, in each folder
  from the one with `.git` down to the chat's. It lists the skills of
  `.agents/skills` in the same folders and in the home folder, and the model
  reads one when it fits or when the person names it. It looks again before
  each model call and tells the model what changed `[d981d2b]`.
