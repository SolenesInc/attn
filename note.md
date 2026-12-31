The desktop app no longer crashes when you click at the moment a chat ends while its model picker is open.

The picker has two text fields, a search and a key field. When the daemon says the chat's session ended, the app drops the picker's state. If your click arrived in the same frame, before the app had redrawn, the click took the focus from a field that was still on screen. The UI library then asked that field for its text, and the app assumed the text was always there.

```mermaid
sequenceDiagram
    participant D as Daemon
    participant A as App state
    participant F as Picker's text field
    D->>A: the session ended
    A->>A: drop the picker
    Note over F: still drawn until the next frame
    F->>A: a click takes the focus, give me your text
    A-->>F: before, a crash
    A-->>F: now, there is no text, so nothing to do
```

Clicking outside the picker was never affected: the UI library takes the focus away before it closes a dialog.

The app's other shortcuts that assumed a value was present are gone too. Each now uses the value where it was found, or drops work whose target no longer exists. The linter refuses new ones in `native/`. Locks are the one exception for now: they stay allowed until a following change moves the app to locks that a survived crash cannot leave unusable.
