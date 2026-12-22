# attnx

attnx is attn's own agent, a Rust program from SolenesInc/attnx. It runs in a
chat, behind `chat_agents_enabled` and `attnx_chat_enabled`. Rules for adding
claims: [Harness behavior](../harnesses.md).

## Chat

Runs `attnx serve --stdio --session <file>`, one JSON object on each line of
stdin and stdout, protocol 1. attn never downloads it: set
`attnx_chat_executable` to a build of the repository. Live turn measured: no.
The claims below were checked with the release build of the named commit
against a scripted OpenAI service on 2026-12-22.

- **The session file:** `chats/<session>/<agent session>.db` in the data
  folder, a SQLite database that attnx locks while it runs. attnx commits each
  step to it before it says so, except the text that still streams
  `[4009147]`.
- **After a crash:** attn starts attnx again with the last `position` it
  stored, and sends again each message that attnx has not confirmed. attnx
  counts one `request` once, asks the model again for an answer that broke
  off, and never runs an interrupted command again `[4009147]`. attn then
  empties the words of the broken answer and writes the new ones as a new
  entry.
- **A lost session:** when the file does not hold the position, attnx sends
  `lost` and `refused` and exits with code 1 `[4009147]`. attn says so in the
  chat, and the next message starts a new session.
- **The key:** `OPENAI_API_KEY` from `attnx.openai_key`. attnx removes the key
  and `ATTNX_MCP_SERVERS` from the environment of its commands and of the MCP
  servers that it starts `[4009147]`. A command can still read the key from
  attnx's own process, as any program of the same user can. An outpost reads
  the key from the home each time it starts attnx, and stores it nowhere. attn
  stops attnx after a run that ended because the model failed, so the next run
  starts with the key that is set then.
- **Tools:** `read`, `write`, `edit` and `bash`, `codemode`, which runs a
  program that calls the others `[283cc66]`, and those of the MCP servers in
  `ATTNX_MCP_SERVERS`, named `mcp__<server>__<tool>`. attn passes its own
  server there because its host journals stdin. A server that does not work
  delays each start by up to 30 seconds and is a `problem` `[4009147]`, which
  the chat shows once until it changes.
- **Approvals:** attnx runs the tools in `freeTools` and asks about every
  other call. Accept edits frees the three file tools, `codemode` and attn's
  approved tools. A call that a program makes is asked about as any other
  `[283cc66]`. YOLO frees `*`. attnx has no mode in which a model decides.
- **Steering:** a steer joins the run once the tools that run now have
  returned. A stop answers each message that the model has not read with
  `unanswered`, and a run that fails leaves them waiting in attnx until attn
  withdraws them `[4009147]`. attn sends each again, unless the person's Stop
  took it back. Each time it goes under a new `request`, because attnx never
  takes one `request` twice `[4009147]`.
- **Models and efforts:** `attnx models` prints both without a key, from
  OpenAI's documentation, because OpenAI's API lists only ids `[4009147]`. A
  chat that names no model runs the first one.
- **What it lacks:** compaction, context files such as `AGENTS.md`, and skills
  `[4009147]`. `/compact` ends with "attnx cannot compact a chat yet".
