# A click outside "Find a note" closes it instead of crashing the app

Clicking anywhere outside the "Find a note" panel now closes the panel, in an Editor tile and in the fullscreen Notebook. Before, the click ended the whole app.

One click does two things in order. First the panel hears a press outside itself and closes, which drops the text you were searching for. Then the same press takes the keyboard focus away from the search field. As focus leaves a field, the UI library asks that field whether a character is half typed. The field looked for the text that had just been dropped, and the app panicked.

```mermaid
sequenceDiagram
    participant P as Press outside
    participant F as Find a note
    participant T as Its text field
    P->>F: close, the search text is dropped
    P->>T: focus leaves, is a character half typed?
    Note over T: before, the text must exist, so the app panics
    Note over T: now, the text is gone, so nothing is half typed
```

attn's text fields can now say that their text is gone (`on_edit_opt`), as the UI library's own fields already could. A field that a press outside can close should use it. Of the panels that close this way, only this one had an unprotected field.

After a click below the panel, the tile shows its empty page and the app goes on:

![The Editor tile after the click, with the panel closed](https://land-feed.caketroll.cloud/m/SolenesInc/attn/474c980e5eb996c0738e32c73be6c34c9758a7478506a62964d2214b82a3a02e.png)
