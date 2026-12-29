Chats on desktop, phone, and outpost machines now handle `/compact`, `/effort`, and `/model` in the daemon, and every chat timeline advertises the commands the active harness and model support. Typing `/effort high` or `/model claude-opus-5-6` changes the chat's settings directly without starting a model turn, and sending `/effort` or `/model` on its own replies with the current setting and usage.

Previously, only `/compact` was intercepted by the daemon and only harness-reported commands appeared in the timeline's command list. Users on phones, outposts, or harnesses that do not publish slash commands had no way to discover or run `/effort` and `/model` from the chat input, and harnesses like Claude Code duplicated built-in command entries.

### How command projection and dispatch work

When the daemon builds a chat timeline, it reads the harness's declared capabilities and the active model's supported effort levels—checking live connection state first (so background `attnx` catalog refreshes take effect immediately) and falling back to the cached model catalog filtered by the active executable. It prepends the supported built-ins (`compact`, `effort` with the model's valid levels as its hint, and `model`) ahead of any harness-reported commands, dropping harness duplicates so each built-in appears once.

How a chat input is routed between built-in daemon commands and harness turns:

```mermaid
flowchart LR
    Input["chat_send (desktop, phone, outpost)"] --> Parse["Parse leading /compact, /effort, /model"]
    Parse -->|Regular prompt| Turn["Dispatch turn to harness"]
    Parse -->|"/compact"| Compact["Start compaction"]
    Parse -->|"Bare /effort or /model"| Usage["Return current value and usage (no turn)"]
    Parse -->|"/effort level"| ValidateEffort["Normalize and validate against model catalog"]
    ValidateEffort -->|Valid| ApplyEffort["Update chat effort (no turn)"]
    ValidateEffort -->|Invalid, unsupported, or attachments| Refuse["Refuse with valid levels or reason (no turn)"]
    Parse -->|"/model id"| ApplyModel["Switch model, keep supported effort or clear it (no turn)"]
```

Example responses for bare usage, valid updates, refusals, and model switches:

```text
> /effort
Current effort: high. Usage: /effort <off|low|medium|high|xhigh>

> /effort MEDIUM
Effort updated to medium.

> /effort turbo
Refused: effort "turbo" is not supported for this model (supported: off, low, medium, high, xhigh).

> /model sonnet-fast-no-effort
Switched model to sonnet-fast-no-effort (effort cleared; no stale applied effort carried over).
```

### Boundaries and trade-offs

- **No wire protocol changes**: built-in commands flow through the existing `ChatState.commands` list and `chat_send` command, so desktop, phone, and outpost clients work without schema changes.
- **Refusals never start a turn**: sending `/effort` or `/model` with attached pictures, a branch point, an unsupported model, or an unverified effort level fails immediately with an actionable message.
- **Clearing effort stays cleared**: when a `/model` switch clears effort (or the user switches to a model that does not support the previous effort), the timeline no longer falls back to the previous model's applied effort.
