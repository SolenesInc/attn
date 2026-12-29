Chats running on `attnx` now list their discovered project and user skills in `/` slash autocomplete alongside attn's built-in commands (`/compact`, `/effort`, and `/model`).

Starting in `attnx` 0.1.13 (`d078fe0`), `attnx serve` sends an additive protocol-1 `skills` message right after `opened`, and again after `configure` or a run's `end` whenever the discovered skill set changes. The `attnx` chat mapper decodes each entry, trims names and descriptions, strips leading `/` characters, drops empty names, and records the list as slash commands with kind `"skill"` through the shared chat-log command path (`Tail::set_commands`), keyed deterministically by the journal byte offset so crash recovery and restarts never duplicate entries.

An empty `skills` list clears earlier skills, switching to another harness drops `attnx`'s skills from the timeline, and older `attnx` releases that send no `skills` message continue to work with an empty skill list.

How discovered skills move from `attnx serve` into the chat timeline and update or clear when skills change on disk or the harness switches:

```mermaid
sequenceDiagram
    participant Attnx as attnx serve (0.1.13+)
    participant Mapper as attnx chat mapper
    participant Log as chat log & timeline

    Attnx->>Mapper: opened (protocol 1)
    Attnx->>Mapper: skills [{name, description}]
    Mapper->>Log: Notice(commands, kind="skill")
    Log-->>Log: ChatState.commands = [compact, effort, model, ...skills]

    Note over Attnx,Log: Skill added or removed on disk, followed by configure or run end
    Attnx->>Mapper: skills [...] (or [])
    Mapper->>Log: Notice(commands) only when list changed
    Log-->>Log: Updated skills (or cleared on [])

    Note over Log: User switches chat to another harness
    Log-->>Log: Drops attnx skills immediately
```
