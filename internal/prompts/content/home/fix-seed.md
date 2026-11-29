These records of the home name folders that don't exist on {{machine}}, the home's machine, so the work they start fails there. Point each one at the folder on {{machine}} that holds the same thing, with the command its entry names. Run `attn home paths` first and last: it lists what is left, and an entry leaves it as soon as its folder exists or its record names another.

{{paths}}

Finding the folder:
- An entry that names a remote: look on {{machine}} for a clone of the same remote. If there is none, clone it into the projects folder.
- Any other entry: if you can't tell which folder on {{machine}} holds the same thing, ask the user with `attn ask`, and put the path in the ask's subject so the user sees the ask beside it.
- Never create an empty folder to clear an entry. The entry would leave the list while the record still points at nothing it can use.

Done when `attn home paths` lists nothing. Then harvest this seed.
