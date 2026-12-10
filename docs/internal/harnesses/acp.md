# agy, OpenCode and Pi over ACP

The `agy`, `opencode` and `pi` harnesses run agents that speak ACP over
stdio, as [Claude chat](claude-chat.md) does, behind `chat_agents_enabled`.
This file holds where each differs from Claude chat. None starts work by
itself, so attn opens no run for what one sends with no prompt open
(`OwnWork`). None marks a command it leaves running, as Claude does, so attn
cannot tell an idle agent from one whose command still runs, and keeps each
agent while its chat is open (`MarksBackground`). Rules for adding claims:
[Harness behavior](../harnesses.md). Versions are agy's, OpenCode's and
pi-acp's. The fake plays attn's own journal of agy and
Pi, and answers OpenCode's handshake from its journal and its prompts as the
scripted agent does (`internal/fakeagent/journals/`).

| | agy | OpenCode | Pi |
|---|---|---|---|
| Command | `agy acp` | `opencode acp` | `pi-acp`, which runs `pi` over pi's own RPC |
| attn's tools | yes, over HTTP | yes, over HTTP | none |
| attn's instructions | under `_meta` | in front of a session's first prompt | none |
| Skill folder attn fills | `~/.agents/skills` | `~/.agents/skills` | `~/.agents/skills` |
| Own work | no | not measured | not measured |
| Stops when idle | no | no | no |
| Model and effort picked in the chat | both | model only | neither |
| Live turn measured | yes | no sign-in | no sign-in |
| Sign out attn runs | none | `opencode auth logout` | none |

## agy

- **Tools:** `initialize` states no `mcpCapabilities`, yet `session/new`
  takes an HTTP server: a turn on a test account called attn's `presence`
  and answered with the chat's name `[1.5.24]` (probe on 2026-12-08). The
  definition's `HTTPTools` says so, since the capability does not.
- **Instructions:** `initialize` states `_meta.antigravity.systemPrompt.append`
  and no `sessionCapabilities.systemPrompt`, so attn appends its launch
  instructions as `_meta.antigravity.systemPrompt.append` on `session/new`
  and `session/load` `[1.5.24]` (the definition's `InstructionsMeta`).
- **No own turns:** agy runs a background command, and a one-time or
  recurring `/schedule`, inside the prompt that started it, and answers that
  prompt only when the work ends. Probe on 2026-12-08: no update arrived with
  no prompt open `[1.5.24]`. A user sees the chat working until the work
  ends or they stop it, and a stop ends the schedule with the prompt. Sigma's
  `packages/agy/README.md` describes own turns on 1.5.13; 1.5.24 starts none,
  so its definition leaves `OwnWork` unset and no turn ends without a Stop
  hook.
- **A late end after a stop:** after it answers a cancelled prompt
  `cancelled`, agy sends one more `tool_call_update` that fails the stopped
  call `[1.5.24]`. attn applies it to the call in the run that ended and
  opens no work for it.
- **Permissions:** request ids are strings (`"1"`), and each request in the
  probe offered only `allow_once` and `reject_once` `[1.5.24]`.
- **Model and sign-in:** `session/new` offers config options of category
  `model` and `thought_level` (`low`, `medium`, `high`, `xhigh`), so a chat
  picks both as Claude chat does `[1.5.24]`. agy signs in through the
  keyring and `~/.config`: run it with `HOME` and `XDG_CONFIG_HOME` in a
  tool home and `DBUS_SESSION_BUS_ADDRESS` naming no socket, as
  `sign-in.sh` does for Sigma's agy, or it uses and can overwrite the
  user's own sign-in `[1.5.24]`.
- **Its own login:** with the client's `auth.terminal`, `initialize` adds
  `terminal-login` of type `terminal` with args `--login` ("Log in with
  your Google account by pasting a code in a terminal; works over SSH"), so
  attn runs `agy acp --login` in a terminal. Signed out, `session/new`
  answers -32000 `Authentication required` `[1.5.24]` (probe on
  2026-12-08).
- **Skills:** a skill in `~/.agents/skills` is listed in
  `available_commands_update` after `session/new` `[1.5.24]`.
- **Download:** Google's updater names the newest agy for each platform at
  `…/manifests/<os>_<cpu>.json`, with the archive and its sha512;
  the archive holds one program, `antigravity`, which answers `--version`
  and `acp` as agy does, its `initialize` listing the same `terminal-login`
  `[1.5.27]` (probe on 2026-12-09). The manifest names only the newest, so
  attn pins 1.5.27; agy updates itself in place once it runs (Sigma's
  `packages/agy/src/install.ts`), so attn never offers Update for it: the
  pinned version would replace a newer one.
- **No sign-out:** neither `agy --help` nor `agy acp --help` lists a logout
  `[1.5.27]` (probe on 2026-12-10), so attn hides Sign out for it.
  `initialize` states `agentCapabilities.auth.logout` `[1.5.24]`, which
  attn does not call.

## OpenCode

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

## Pi

- **No tools:** pi-acp states `mcpCapabilities.http` false and keeps a
  session's `mcpServers` without passing them to pi
  (`dist/index.js`) `[0.0.35]`, so a stdio server would not reach pi
  either. attn names none.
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
