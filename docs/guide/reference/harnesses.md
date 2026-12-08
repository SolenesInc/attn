# Harnesses

Attn hosts coding agent CLIs as they are. Claude Code, Codex, and Sigma are built into Attn. You can add other harnesses with plugins.

## Capability table

<!-- BEGIN GENERATED HARNESS TABLE -->
| Capability | agy | Claude Code | Claude | Codex | Codex chat | OpenCode | Pi | Sigma | Plugin harness |
|---|---|---|---|---|---|---|---|---|---|
| Offered by default | Experimental (`chat_agents_enabled`) | Yes | Experimental (`chat_agents_enabled`) | Yes | Experimental (`chat_agents_enabled`) | Experimental (`chat_agents_enabled`) | Experimental (`chat_agents_enabled`) | Experimental (`sigma_enabled`) | While plugin is connected |
| Executable setting | `agy_executable` (`ATTN_AGY_EXECUTABLE`, default `agy`) | `claude_executable` (`ATTN_CLAUDE_EXECUTABLE`, default `claude`) | `claude-chat_executable` (`ATTN_CLAUDE_CHAT_EXECUTABLE`, default `claude-agent-acp`) | `codex_executable` (`ATTN_CODEX_EXECUTABLE`, default `codex`) | `codex-chat_executable` (`ATTN_CODEX_CHAT_EXECUTABLE`, default `codex-acp`) | `opencode_executable` (`ATTN_OPENCODE_EXECUTABLE`, default `opencode`) | `pi_executable` (`ATTN_PI_EXECUTABLE`, default `pi-acp`) | `sigma_executable` (`ATTN_SIGMA_EXECUTABLE`, default `sigma`) | Owned by plugin (optional `<harness>_executable`) |
| Resume closed session | No | Yes | No | Yes | No | No | No | Yes | Declared (`resume`) |
| YOLO approval bypass | No | Yes | No | Yes | No | No | No | Yes | Declared (`yolo`) |
| Auto-approve | No | Yes | No | Yes | No | No | No | Yes (unreviewed) | No |
| Automation executable override | No | Yes | No | No | No | No | No | No | No |
| Initial prompt and delegation | Yes | Yes | Yes | Yes | Yes | Yes | Yes | Yes | Declared (`initial_prompt`) |
| Launch guidance | No | Yes | No | Yes | No | No | No | Yes | Declared (`launch_instructions`) |
| Model pin | Yes | Yes | Yes | Yes | Yes | Yes | No | Yes | Declared (`model_pin`) |
| Effort pin | Yes | Yes | Yes | Yes | Yes | No | No | Yes | Declared (`effort_pin`) |
| Model discovery | Yes | Yes | Yes | Yes | Yes | Yes | No | Yes | Declared (`model_discovery` or `server_binding`) |
| Context window cap | No | Yes | No | Yes | No | No | No | No | No |
| Automation advisor model | No | Yes | No | No | No | No | No | No | No |
| One-shot calls (background tasks and `attn model`) | No | Yes | No | Yes | No | No | No | Yes | No |
| Session activity lines | Yes | Yes | Yes | Yes | Yes | Yes | Yes | Yes | With `server_binding` and `watch` ability |
| Lost-terminal state recovery | From server | From terminal claims | From server | From terminal claims | From server | From server | From server | From server | From terminal claims, or from server (`server_binding`) |
| Folder trust pre-check | No | Yes | No | Yes | No | No | No | No | No |
<!-- END GENERATED HARNESS TABLE -->

Compact on close (`attn agent close --self --compact`, and `attn seed wait` when it closes a session) runs over a harness's direct channel or server: the [Claude mod](using-claude-mod.md) for Claude Code, [shared Codex](using-shared-codex.md) for Codex, the [Sigma](using-sigma.md) server for Sigma, a plugin that declares `message_delivery` and `compaction`, or a server-backed plugin that declares the `compact` ability. Claude Code and Codex sessions compact on your home machine and on an outpost, and plugin sessions on your home machine only.

Kept conversation copies in the Ledger are supported for Claude Code (see [Sessions](sessions.md)).

## Choosing a harness

Attn requires an explicit harness choice and does not fall back to a built-in default when you start a session, add a crew member, delegate from a shell, or configure an automation or background agent. Pick a harness in **Settings → Agents and models**, in the launcher, in crew setup and in automations. Pick a provider in **Settings → Background agents**: Attn runs it on Sigma while Sigma is on and signed in to it, and otherwise on the installed Claude Code or Codex that answers through it.

For how delegations choose a harness (including delegating from a shell), see [Delegation](delegation.md).

## Harness-specific pages

- [Using the Claude mod](using-claude-mod.md): direct delivery and compaction for Claude Code sessions.
- [Using shared Codex](using-shared-codex.md): Codex terminals sharing one app-server, updates, and folder trust.
- [Using Sigma](using-sigma.md): experimental server-backed Sigma sessions, providers, and approvals.
- [Writing a harness plugin](writing-harness-plugins.md): custom harnesses with `driver.register`, capabilities, logos, and `attn-app-server-v2`.
