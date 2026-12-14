# Pi

Pi runs in a chat, behind `chat_agents_enabled`. Rules for adding
claims: [Harness behavior](../harnesses.md).

## Chat

The chat adapter runs `pi-acp` over stdio, with the ACP adapter
[Claude Code's chat](claude.md#chat) uses; this part lists where Pi
differs. Pi starts no work by itself, so attn opens no run for what it
sends with no prompt open (`OwnWork`). It marks no command it leaves running,
as Claude Code does, so attn cannot tell an idle agent from one whose command
still runs, and keeps the agent while its chat is open (`MarksBackground`).
Versions are pi-acp's. `pi-acp` runs `pi` over pi's own RPC. The fake answers
`initialize` and a signed-out `session/new` from attn's own journal of Pi
(`internal/fakeagent/journals/`); no signed-in Pi was recorded, so once signed
in it answers as the scripted agent does.

- **Skill folder attn fills:** `~/.agents/skills`.
- **Stops when idle:** no.
- **Live turn measured:** no; no sign-in exists for a test account.

- **No tools:** pi-acp states `mcpCapabilities.http` false and keeps a
  session's `mcpServers` without passing them to pi
  (`dist/index.js`) `[0.0.35]`, so a stdio server would not reach pi
  either. attn names none.
- **Instructions:** pi-acp states no `sessionCapabilities.systemPrompt`
  `[0.0.35]`, so attn puts its launch instructions in front of the first
  prompt of each session, worded for the `attn` command. Whether pi's shell
  passes attn's environment on is not measured.
- **Sign-in:** with no pi sign-in, `session/new` fails `-32000
  Authentication required` `[0.0.35]`, which the chat shows as a failed
  end of its first run. No sign-in exists for a test account, so no live
  turn was run. `initialize` lists `pi_terminal_login` of type
  `terminal` with args `--terminal-login`, which attn runs as
  `pi-acp --terminal-login` in a terminal `[0.0.35]`.
- **No sign-out:** pi-acp has no logout flag, and pi signs out only with
  `/logout` inside its own TUI `[0.0.35, pi 1.3.0]` (probe on 2026-12-10),
  so attn hides Sign out for it.
- **Download:** pi-acp ships on npm only and runs `pi` from `PATH`, so attn
  installs `pi-acp` 0.0.35 with `@earendil-works/pi-coding-agent` 1.3.0
  into its own folder.
- **Skills:** pi reads `~/.agents/skills` and `~/.pi/agent/skills`
  (pi 1.3.0 source).
