# OpenCode

OpenCode runs in a chat, behind `chat_agents_enabled`. Rules for adding
claims: [Harness behavior](../harnesses.md).

## Chat

The chat adapter runs `opencode acp` over stdio, with the ACP adapter
[Claude Code's chat](claude.md#chat) uses; this part lists where OpenCode
differs. OpenCode starts no work by itself, so attn opens no run for what it
sends with no prompt open (`OwnWork`). It marks no command it leaves running,
as Claude Code does, so attn cannot tell an idle agent from one whose command
still runs, and keeps the agent while its chat is open (`MarksBackground`).
Versions are OpenCode's. The fake answers OpenCode's handshake from its
journal and its prompts as the scripted agent does (`internal/fakeagent/journals/`).

- **Skill folder attn fills:** `~/.agents/skills`.
- **Stops when idle:** no.
- **Live turn measured:** no; no sign-in exists for a test account.

- **Tools, and instructions in the first prompt:** `initialize` states
  `mcpCapabilities.http`, no `systemPrompt`, and `_meta.steering`
  `[2.4.5]`. attn gives it its HTTP server, and it lists attn's tools after
  `session/new` with no turn. It has no way to take launch instructions in
  a session call, so attn puts them in front of the first prompt each of its
  sessions takes: a new chat's, and the first after a start-over. A resumed
  session took them already. Whether OpenCode follows them was not measured.
- **No sign-in needed to open:** `initialize` and `session/new` answer
  with no account, and `session/new` offers a config option of category
  `model` and none of `thought_level`, so a chat picks its model alone; a
  prompt needs `opencode auth login` `[2.4.5]`. No sign-in exists for a test account, so no live turn was run.
- **Its own login:** `initialize` lists `opencode-login`, whose
  description says to run `opencode auth login` and which is not of type
  `terminal` `[2.4.5]`, so attn runs `opencode auth login` in a
  terminal. Nothing in a session says whether it is signed in, so it lists
  as `unconfirmed`, offering its sign-in beside its models
  (`SignInUnconfirmed`).
- **Its own logout:** `opencode auth logout` logs out of a saved account,
  with an account picker when it names none `[2.4.5]` (probe on
  2026-12-10).
- **Skills:** `~/.agents/skills`, `~/.claude/skills` and
  `~/.config/opencode/skill(s)` are all listed after `session/new`
  `[2.4.5]` (probe on 2026-12-08).
- **Download:** each GitHub release names a sha256 `digest` for its
  archives, which hold one program, `opencode` `[2.4.5]`. 2.4.6 also lists
  `opencode-login` as type `terminal` with args `--login` `[2.4.6]` (probe
  on 2026-12-09).
