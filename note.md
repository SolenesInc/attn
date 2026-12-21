**A screen's command now runs only from a person's own act**

A module screen's `attn.run` could run from a hover, a field taking the keyboard, or a drag's move: anything a person didn't mean as a request. Now Rune's `around` hook hears the event's kind (one change in attn's Rune fork, pin c60948d → 937db1327), and attn lets a command through only for a press, a middle press or a link's press. attn's own nodes still run keys, typed text, pastes, submits, menu picks and drops as presses. A hover, a drag's move (Rune's and attn's `ui.drag`), a list's visible rows and a field's `onFocus` get none; the script sees the same "from the person's own press or key" error it gets from `render`.

Behind `modules_enabled`. Nothing a script sees changes besides that refusal. No built-in module ran a command from those handlers.
