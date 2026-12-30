# Chats switch, go back and compact the old way again

Last night's landing 7053fbf2a8 is taken back. It moved switching a chat to another agent app, going back, and compacting onto stored chat tasks. With it a chat could stay on "working" for good.

What happened in the caught case: a person switches a chat from Codex to Claude. attn notes which app's code does each piece of the chat's work. When the switch ended just as Claude's work was being stored, attn threw that note away with the old ones. Codex's side then took over Claude's work and wrote to Claude in a language that Claude does not speak.

```mermaid
sequenceDiagram
    participant S as Switch task
    participant L as Notes: who does which work
    participant D as Claude's work
    D->>L: note "Claude does this"
    S->>L: switch ended, drop notes of finished work
    Note over L: Claude's work is not stored yet,<br/>so its note goes too
    D->>L: who does this?
    L-->>D: whoever asked last: Codex
```

Five chat tests in `internal/daemon` failed or hung on main since then, and passed on the commit before it. At least two of them involve no switch, and their cause is not known yet. That is why the change goes back whole instead of being repaired in place.

Also gone until it returns: ending an agent that went silent, and going on with a go-back after attn restarts.

A chat that ran on the newer build opens as before. Read in the code, not run: the older code ignores the new fields. A chat that was in the middle of a switch or a go-back during the update is the exception.

The work returns with both causes repaired and with these tests run before it lands.
