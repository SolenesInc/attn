A phone still running v0.19.0 can now open a bot's skills and their text files from a v0.20.0 home instead of crashing into a script error card.

The bots module stays on module API 1 so older phones keep drawing bot chat cards and bot details during the window when a home upgrades before the phone app updates. When a phone opened a skill or a text file inside one — either from the Skills tab or from "Open skill" on a skill-change card in chat — the read-only skill view unconditionally called the new read-only editor (`ui.editor`), which does not exist in the v0.19.0 phone runtime.

The read-only skill view (`read_only` in `internal/modules/builtin/bots/skills.luau`) now checks whether `ui.editor` is available before calling it. Desktop and updated v0.20.0 phones still draw the read-only editor unchanged, while phones without `ui.editor` fall back to formatted markdown (`ui.md`) for skill steps and markdown files and monospaced wrapped text (`ui.text`) for code and plain-text files.

```mermaid
flowchart LR
  open["Open skill or text file"] --> check{"ui.editor present?"}
  check -- "Yes (desktop, v0.20.0+ phone)" --> editor["ui.editor (readOnly)"]
  check -- "No (v0.19.0 phone)" --> lang{"Code or plain file?"}
  lang -- "No (steps, .md)" --> md["ui.md in box"]
  lang -- "Yes" --> mono["monospaced ui.text in box"]
```
