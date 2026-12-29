Background commands in an attnx chat no longer spam raw multi-line scripts into the timeline when they finish mid-turn. When a background command wakes an idle chat, or is cut short by an attnx exit, the chat now shows a single-line notice using the command's short description when present and otherwise the first non-empty line of the command clipped to 240 characters. Live background task labels in attnx and fallback background notices in Claude Code use the same one-line label.

attnx `bash` calls that pass a `description` argument now store it on the call's title, matching Claude Code and ACP harnesses. The timeline projects that title into the call's summary while keeping the full multi-line command on the call and on approval cards. Existing attnx releases that omit `description` fall back cleanly to the clipped first line of the command; a companion change in `SolenesInc/attnx` adds the optional `description` parameter.

When an attnx background command finishes while the chat is idle, `attnx serve` emits the committed background item before flipping status to working. Checking whether a turn is open in the attnx mapper therefore separates idle wake-ups from mid-turn completions without touching process-exit interruption notices.

The sequence below contrasts mid-turn completion with an idle wake-up across `attnx serve` and the daemon's chat mapper:

```mermaid
sequenceDiagram
  participant A as attnx serve
  participant M as attnx mapper
  participant T as chat timeline

  Note over A,T: Mid-turn completion (turn open)
  A->>M: Item::Background (call, end)
  M-->>M: turn is open -> skip background notice
  A->>M: Message::Background (remaining calls)
  M->>T: update live background tasks (one-line command_label)

  Note over A,T: Idle wake-up (turn closed)
  A->>M: Item::Background (call, end)
  M->>T: add background notice ("<command_label> finished")
  A->>M: Message::Status (working: true)
  M->>T: open wake-up run
```

A shared helper (`command_label` in `rust/attn-chats/src/chat/calls.rs`) selects the first non-empty trimmed line from the call's title, falling back to its command subject, and clips past 240 Unicode characters with `…`. Both the attnx mapper (for live background tasks and background notices) and the Claude Code stream-json mapper (when a task notification arrives without a cached task description) now call it instead of copying the raw command string.
