A dialog can now ask for a value and refuse one that does not fit while it is still open. What you typed stays, the reason shows under the field, and typing takes the reason away. Before, only the context window cap did this, with code of its own.

You can now also **set the memory limit of one agent in the Machines tile**: click the agent, then **Memory limit…**. An empty field means the normal limit, which the field shows in grey. Until now this took a command in a terminal. The button appears only for an agent that attn limits. A size above what all agents may use together is refused in the dialog:

![The memory limit dialog refuses 90 GB under the field](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b72226db48f7421bed2ae4d5c3557e639cd27f2959ed5a28531265f5970fdc5c.png)

Six of attn's own dialogs moved to the built-in module that draws dialogs: remove a bot, delete a board, cancel a wait, merge a pull request, cap an agent's context window, and name a new desktop. If you changed that module, or picked another module's screen for dialogs, these six follow it too.

They look and work as before, with these differences:

- The cap dialog puts the agent's name in quotes, and says "Enter a whole number" when the text is not one.
- In the dialog that names a desktop, **Use this name** is always enabled, and refuses an empty name.
- **Cancel wait** still has the keyboard when its dialog opens, but shows its focus ring only when you came by keyboard, as the other dialogs do.
- Quit by keyboard works while any of these dialogs is open.

The cap dialog before:

![The context window cap dialog, drawn by its own code](https://land-feed.caketroll.cloud/m/SolenesInc/attn/eb47a526ad088e5cd5619aa3c56dceb7c450c02348ec42f4a282f2f5685a4f7e.png)

And after:

![The same dialog, drawn by the dialogs module](https://land-feed.caketroll.cloud/m/SolenesInc/attn/affd975466761c1f5526c342ca512329cd978c29707279ac5bb80ab0a98d34f9.png)

## For modules and surfaces

`attn.prompt` asks for one value. A field can say what it takes with `type`: text, a whole number, a number, or an amount of memory such as 60GB. `required`, `min` and `max` narrow it. The module gets a number, not text. It can also pass `check`, a function that runs before the dialog closes and can still refuse, such as when saving failed:

![A module's dialog refuses 12 where 1 to 10 fits](https://land-feed.caketroll.cloud/m/SolenesInc/attn/0df006c3932771e2e3fd1cfab5e75ee5d6a1dc6254908e69b28dd3cf8edb5a40.png)

`attn.dialog` takes several fields in `body`. Its extra buttons close the dialog at once and do not check the fields.

The fields of a surface take the same options, in a form, in steps, or alone, on the computer and on the phone. A phone app from before this change ignores them and sends what the person typed as text.

A surface's field on the phone refuses 7 where 1 to 5 fits:

![The phone app shows the reason under the field](https://land-feed.caketroll.cloud/m/SolenesInc/attn/49ce5cd8293f0514f82874f2e37b2bc2ee83d265893ce3cafafa2224c9035d90.png)

```mermaid
flowchart LR
  P[Person presses yes] --> T{Does each value fit its type?}
  T -- no --> R[Reason under the field, dialog stays]
  T -- yes --> C{Does the asker accept it?}
  C -- no, with a reason --> R
  C -- yes --> X[Dialog closes, asker gets the values]
```

One small library now reads every number and size: in these fields, in the number questions of an ask, and in the memory limit settings. The phone app has a copy in its own language, and both are tested with the same examples. Asks accept and refuse what they did before.

A chat that runs only inside a server it shares with other chats has no row in the Machines tile. Its limit is still set with `attn session memory`.
