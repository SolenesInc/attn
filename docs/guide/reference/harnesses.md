# Harnesses

Attn hosts coding agent CLIs as they are. Claude Code, Codex and OpenCode are built into Attn. You can add other harnesses with plugins.

## Capability table

<!-- BEGIN GENERATED HARNESS TABLE -->
| Capability | agy (chat) | Attnx (chat) | Claude Code (terminal) | Claude Code (chat) | Codex (terminal) | Codex (chat) | OpenCode (terminal) | OpenCode (chat) | Pi (chat) | Plugin harness |
|---|---|---|---|---|---|---|---|---|---|---|
| Offered by default | Experimental (`chat_agents_enabled`) | Experimental (`chat_agents_enabled`, `attnx_chat_enabled`) | Yes | Experimental (`chat_agents_enabled`) | Yes | Experimental (`chat_agents_enabled`) | Yes | Experimental (`chat_agents_enabled`) | Experimental (`chat_agents_enabled`) | While plugin is connected |
| Executable setting | `agy_chat_executable` (`ATTN_AGY_CHAT_EXECUTABLE`, default `agy`) | `attnx_chat_executable` (`ATTN_ATTNX_CHAT_EXECUTABLE`, default `attnx`) | `claude_terminal_executable` (`ATTN_CLAUDE_EXECUTABLE`, default `claude`) | `claude_chat_executable` (`ATTN_CLAUDE_CHAT_EXECUTABLE`, default `claude`) | `codex_terminal_executable` (`ATTN_CODEX_EXECUTABLE`, default `codex`) | `codex_chat_executable` (`ATTN_CODEX_CHAT_EXECUTABLE`, default `codex-acp`) | `opencode_terminal_executable` (`ATTN_OPENCODE_EXECUTABLE`, default `opencode`) | `opencode_chat_executable` (`ATTN_OPENCODE_CHAT_EXECUTABLE`, default `opencode`) | `pi_chat_executable` (`ATTN_PI_CHAT_EXECUTABLE`, default `pi-acp`) | Owned by plugin (optional `<harness>_terminal_executable`) |
| Resume closed session | No | No | Yes | No | Yes | No | Yes | No | No | Declared (`resume`) |
| YOLO approval bypass | Yes | Yes | Yes | Yes | Yes | Yes | Yes | Yes | No | Declared (`yolo`) |
| Auto-approve | No | No | Yes | No | Yes | No | Automations only (unreviewed) | No | No | No |
| Automation executable override | No | No | Yes | No | No | No | No | No | No | No |
| Initial prompt and delegation | Yes | Yes | Yes | Yes | Yes | Yes | Yes | Yes | Yes | Declared (`initial_prompt`) |
| Launch guidance | No | No | Yes | No | Yes | No | Yes | No | No | Declared (`launch_instructions`) |
| Model pin | Yes | Yes | Yes | Yes | Yes | Yes | Yes | Yes | Yes | Declared (`model_pin`) |
| Effort pin | Yes | Yes | Yes | Yes | Yes | Yes | Yes | No | Yes | Declared (`effort_pin`) |
| Efforts per model | No | No | No | No | No | No | Yes | No | No | Declared (`model_efforts`) |
| Model discovery | Yes | Yes | Yes | Yes | Yes | Yes | Yes | Yes | Yes | Declared (`model_discovery`) |
| Context window cap | No | No | Yes | No | Yes | No | No | No | No | No |
| Automation advisor model | No | No | Yes | No | No | No | No | No | No | No |
| One-shot calls (background tasks and `attn model`) | No | No | Yes | No | Yes | No | Yes | No | No | No |
| Session activity lines | Yes | Yes | Yes | Yes | Yes | Yes | No | Yes | Yes | No |
| Lost-terminal state recovery | From server | From server | From terminal claims | From server | From terminal claims | From server | From terminal claims | From server | From server | From terminal claims |
| Folder trust pre-check | No | No | Yes | No | Yes | No | No | No | No | No |
<!-- END GENERATED HARNESS TABLE -->

Compact on close (`attn agent close --self --compact`, and `attn seed wait` when it closes a session) runs over a harness's direct channel or server: the [Claude mod](using-claude-mod.md) for Claude Code, [shared Codex](using-shared-codex.md) for Codex, or a plugin that declares `message_delivery` and `compaction`. Claude Code and Codex sessions compact on your home machine and on an outpost, and plugin sessions on your home machine only.

Kept conversation copies in the Ledger are supported for Claude Code (see [Sessions](sessions.md)).

## Choosing a harness

Attn requires an explicit harness choice and does not fall back to a built-in default when you start a session, add a crew member, delegate from a shell, or configure an automation or background agent. Pick a harness in **Settings → Agents and models**, in the launcher, in crew setup and in automations. Pick a provider in **Settings → Background agents**: Attn runs it on the installed Claude Code or Codex that answers through it.

For how delegations choose a harness (including delegating from a shell), see [Delegation](delegation.md).

## Models and connections in a chat

The model button under the composer shows the model and effort. For Attnx,
it also says who pays. The button never says what is wrong with a provider:
a card in the chat does, or Enter opens the picker.

In a new Attnx chat without a model, Enter opens the picker. Your words
stay in the composer. Connecting a provider or choosing a model never sends
them. Press Enter in the composer to send.

**⌘⇧M** (**Ctrl+Shift+M** on Linux) opens the picker. Arrow keys move
between agents, providers, models, and efforts. Enter picks the model
with the marked effort. If no effort is marked, Enter leaves it unset.
Press → from the model to choose a level.

Search lists matching models by payer. A provider that isn't connected
appears once with the number of matches. **More models**
expands a group to show older models and variants.

Each Attnx provider has its own connection:

- **OpenAI** uses your ChatGPT account on the machine where you sign in.
  **Sign in with ChatGPT** opens a terminal with the command ready to run.
  Without a sign-in, your OpenAI key pays. If a sign-in ends, the key
  stays unused until you sign out. attn says **ChatGPT**
  when your account pays and **ChatGPT (API)** when the key pays.
- **Anthropic** uses your Anthropic key.
- **OpenCode Go** and **OpenCode** share one OpenCode key, so saving or
  removing it changes both. **OpenCode Go** needs a Go subscription and
  shows how much of it you have used. **OpenCode** charges your balance,
  also before Go reaches a limit.
  Prices are per million input and output tokens.

On a provider that isn't connected, → opens its connection. **⌘E**
(**Ctrl+E** on Linux) opens or closes the marked provider's connection.
Tab moves between controls. Esc goes back one step. When Attn recognizes a
key you paste in search, it goes to the provider’s key field. Attn checks
the key before saving it at the home. Replacing or removing the key
affects every machine.

**Settings → Chat → Providers** manages connections without changing a
chat's model. **Start on** sets the model for new chats and shows where
another payer applies. A choice in a chat changes only that chat. While
**Start on** has no model, an Attnx chat then asks **Use this model for new
chats?** above your message. Press **Yes** to set it, and **Undo** to take
it back. The line disappears once you send a message.

### When an Attnx agent runs a program

An Attnx agent can run a program, a script that makes many tool calls.
While the agent waits on a program, two icon buttons appear at the end of
the program's line in the chat. **Move to background** lets the agent keep
working while the program runs. **Stop** ends only that program, not the
agent's turn. A program in the background keeps its **Stop** button in the
chat and in the card above the composer until it finishes. Tab moves to the
buttons, and Space presses them.

### When an Attnx run fails

A card in the chat says what went wrong. Its buttons fix the problem:
**Connect** and **Replace key** open the provider that the run used, and
**Choose another model** opens the picker. Nothing runs until you send a
message.

Once the problem is fixed, the card becomes a line. Press the line to see
the error. The chat counts as failed until you send a message, or dismiss
the card or line with **×** or Esc.

### When Attnx cannot open its saved chats

While `attnx_server_enabled` is on and your Attnx can run a server, a profile's
Attnx chats share one Attnx process and one saved file on each machine. Attn
keeps its own copy of each chat, so your chat history stays safe even when Attnx
cannot open that file. What happens next depends on the error:

- **The saved file is damaged.** Attn moves the damaged file aside and starts a
  new one automatically, and each chat continues from Attn's copy.
- **The card says a newer version of Attnx saved this profile's chats.** Attn
  leaves the file untouched. Update Attnx in **Settings → Chat**, then send
  your message again.
- **The card says Attnx stopped before it responded, or did not respond in
  time.** Send your message again to restart Attnx. If it still fails to start,
  update Attnx in **Settings → Chat** and check the executable path under
  **Advanced**.

### When OpenCode Go reaches a limit

If **Use balance** is on in OpenCode Console, OpenCode can charge your
balance until the limit resets. When Attn knows about the limit, it keeps
your message in the composer and shows the reset time. Choose another
model, or dismiss the warning with **×** or Esc and send the message.
Attn doesn't warn again in that chat until the next limit, unless you
restart Attn or switch profiles. When OpenCode charges your balance for a Go
answer, Attn shows the cost after the answer.

## Chat, approvals, and model tiers

**Settings → Chat** (shown while `chat_agents_enabled` is on) configures how chats launch and run on each machine:

- **Launcher starts** (`launcher_lists`): controls whether the launcher shows **CLIs first** (`clis_first`, default), **Chats first** (`chats_first`), **CLIs only** (`clis`), or **Chats only** (`chats`).
- **Your name** (`your_name`): what to call you in a chat's status lines (such as switching the model) and in notices an agent reads when you refuse or stop its call. Changes apply to new lines only. Leave it empty to use your login name on the chat's machine.
- **Advanced** (`<harness>_chat_executable`, per machine): overrides the executable a harness runs in a chat on that machine. Leave it empty to find the default executable on `PATH`, or fall back to the copy Attn downloaded.

**Settings → Approvals** (shown while `chat_agents_enabled` is on) lists the approval rules created when you answer a chat's approval card with **This session** (for that chat) or **Always** (for every chat). Each rule lets the chat's agent run matching calls without asking. Select **Revoke** to make matching calls ask again, except in a chat on YOLO.

**Settings → Models** (`model_tier_overrides`) maps each harness's models to three intelligence tiers (**Light**, **Standard**, and **Deep**) across profiles on this daemon:

- Each adapter shows its **Light default** and **Deep default** (when none is found, the harness decides) and offers **Refresh** where the harness supports model discovery.
- Pick a tier on any model row to override Attn's default mapping. Select **Reset** (or press Delete or Backspace on the tier control) to restore Attn's mapping.

## Harness-specific pages

- [Using the Claude mod](using-claude-mod.md): direct delivery and compaction for Claude Code sessions.
- [Using shared Codex](using-shared-codex.md): Codex terminals sharing one app-server, updates, and folder trust.
- [Writing a harness plugin](writing-harness-plugins.md): custom harnesses with `driver.register`, capabilities, and logos.
