Editing a bot's skill folder outside a run no longer splits into extra versions when the resting bot's session state updates.

Previously, the daemon scanned a bot's skill folder on every `SESSION_STATE_CHANGED` event whose state was resting (`idle` or `waiting_input`). That included the initial launch transition (`"" -> idle`) right after creating a bot, as well as idle-to-idle updates such as snoozing or settling the chat. Any of those bypassed the 60-second quiet window (`SKILLS_QUIET`) meant to let external editors finish writing before saving a version and card. Under load, the asynchronous initial-idle reaction could land between file writes and create an unexpected intermediate version.

Skill scanning after a run now triggers from the session monitor reaction (`react_monitor_view`) only when a bot leaves a running state (`working` or `pending_approval`) for a non-running state. External edits while resting continue to wait for the 60-second quiet timer, while bot creation (`new_bot`), daemon startup (`Step::KeepBotSkills`), and page or CLI mutations still snapshot synchronously as before.

Before and after: only a run ending triggers an immediate post-run skill scan.

```mermaid
flowchart LR
  subgraph before [Before]
    b1[Any resting SESSION_STATE_CHANGED<br/>launch to idle, snooze, settle, run end] --> b2[bot_run_ended]
    b2 --> b3[keep_skills immediately]
  end
  subgraph after [After]
    a1[Monitor view applied] --> a2{Bot left working or<br/>pending_approval?}
    a2 -->|yes| a3[keep_skills_after_run]
    a2 -->|no| a4[Wait for 60s quiet timer<br/>on external edits]
  end
```
