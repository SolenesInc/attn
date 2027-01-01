Modules are on for everyone. There is no setting to turn them off. Every attn can now run modules, show surfaces that agents open, open files in a module, and let agents call tiles. On a Mac, recordings open in the Video module.

Home is now a desktop like any other, at the top of the list. It starts with three tiles: attn, Sessions and Pull requests. You can move them, close them and add your own. The old Home page, which the app drew by itself, is gone.

![Home as a desktop of tiles, with attn, Sessions and Pull requests](https://land-feed.caketroll.cloud/m/SolenesInc/attn/9620f9a68627470731ff4e0d8736205cdfd2f453ab9bc40017eda64b88cc8472.png)

```mermaid
flowchart TD
  A[Update attn] --> B{Were modules off?}
  B -- yes --> C[Home goes first in the list of desktops]
  B -- no --> D[Home keeps its place]
  C --> E[The stored setting is deleted]
  D --> E
  E --> F[Modules you installed run again]
  F --> G[A program you stopped stays stopped]
```

A new profile opens on Home. An agent that you start from there opens on Home too, because a new agent opens on the desktop in front of you.

**If you edited the Sessions module before this,** your copy still asks for the deleted setting, so it lists bots as plain agents. `attn module restore sessions` brings back the built-in one and deletes your copy. To keep your copy, delete the check of `modules_enabled` from `bots_on` in its `rules.luau`.

![With an older copy of Sessions, the bot Ledger counts as one more working agent, without the Bots list](https://land-feed.caketroll.cloud/m/SolenesInc/attn/1f6a6bf2d1d8cfb1449a48d6cf74cd03d012451eb5dbe6acb6f811594df251ef.png)

A merged pull request now leaves the Pull requests tile at once, as it did on the old Home. Before, its row stayed until the next refresh.

The guide explains what Home is, where modules come from, how to stop a module's program, and how to replace a built-in part. It also says plainly what each thing does, where it used to say that one thing "names" another.
