# Choices work in a module's own screen

A module can draw its own screen with a Luau script. When that screen held a `ui.choice`, the options appeared but pressing them did nothing. Now a press picks, and so do the digit keys while the choice has the keyboard.

Here a script asks for a color and writes the answer under the options. Teal was just pressed:

![A module's screen with Teal picked](https://land-feed.caketroll.cloud/m/SolenesInc/attn/16abf0361001d6d4716428dc63c037c7b4041c5cd1acd8500febe402c4edd35f.png)

A choice can also sit in a form. The form hands over the picks together with the typed fields when the person saves:

```lua
ui.form({ key = "order", submit = "Save", onSubmit = function(e)
    -- e.values.ink is "Teal", e.values.tags is { "core", "apps" }
end }, {
    ui.choice({ key = "ink", options = { "Teal", "Ochre" }, recommended = "Teal" }),
    ui.choice({ key = "tags", options = { "core", "apps", "docs" }, multiple = true, value = { "core" } }),
})
```

- `value` is the pick to start with. `recommended` only marks an option: if the person picks nothing, the answer has no `ink` at all.
- With `multiple`, a second press takes a pick back. A choice of one keeps its pick until another option is pressed.

This form has a choice of one, a choice of several and a text field. The lines below it show what each save handed over:

![A form with choices and what it submitted](https://land-feed.caketroll.cloud/m/SolenesInc/attn/174293f00a54d1423ac1f993abb2faf210af06e115ba6fbf1aa0c5b24a1f47be.png)

## Who remembers the pick

The app does, not the script. A script with no `onChange` still shows what the person picked.

```mermaid
flowchart LR
    P[Person presses Teal] --> A[App keeps the pick<br/>for this drawing, under the choice's key]
    A --> D[Options redraw with Teal picked]
    A --> C[Script's onChange hears the value]
    A --> F[Form's onSubmit gets the value on Save]
```

The pick stays when the script redraws, when the choice is hidden for a while, and when a new version of the module arrives. The same screen drawn in two places keeps two separate picks. Another module taking the tile starts clean, and picks that are no longer among the options are dropped.

A script cannot clear a pick itself. To ask a new question, it gives the choice a new key.

Surfaces, the screens an agent describes in JSON, now use the same picking rules. How they show a refused pick, or one whose outcome is unknown, has not changed.

The phone app does not show these screens yet.
