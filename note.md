Switching profiles in the native app now clears the Garden search field, its search results, open Garden overlays, and any in-flight profile-scoped reads together instead of leaving old search text filtering the next profile.

Previously, each area of the app (`garden`, `automations`, `notifications`, `ledger::worktrees`, `machines`, `sidebar::bots`, and terminal ID lookups) tracked the last profile name on its own and reset fields by hand whenever it noticed a change. That pattern drifted: Garden's search field was missed by its manual reset, and newly added fields could survive a switch silently.

All per-profile window state now lives inside one boxed `ProfileScope` on the window, holding the active profile id, its monotonic request generation (`ProfileGen`), and each module's per-profile state. Both the main window and popped-out tile windows call `State::sync_profile` whenever the selected profile changes, which replaces the whole `ProfileScope` in one step, pops profile-scoped overlays, clears profile-bound notices and callouts, and resets terminal resolution caches.

How a profile switch resets window state and drops stale replies:

```mermaid
flowchart LR
    Switch["Profile changes<br/>(main or pop-out window)"] --> Sync["State::sync_profile"]
    Sync --> Replace["Replace Window::profile<br/>(new ProfileScope + next ProfileGen)"]
    Sync --> Clear["Pop profile overlays,<br/>clear profile notices/callouts,<br/>reset terminal ID caches"]
    Replace --> OldReplies["Late replies from old ProfileGen<br/>dropped before callback"]
    Replace --> Fresh["Open views re-read<br/>for the new profile"]
```

State that should outlive a profile switch stays outside `ProfileScope` on the window itself:

- Half-written text on a seed (`garden.edits`), collaborative plan editors (`garden.plan_editors`), and the automation form stay window-lifetime so switching away and back does not lose typed drafts. Spot writes and board replant note-to-transition chains run unscoped so an in-flight save or refusal always finishes, while keyboard focus and board-walk updates are skipped if the window has moved to another profile.
- View preferences such as Garden's `Now`/`All` lens, dock vs. expanded mode, and Machines host cards stay on the window across switches.
