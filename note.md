# A plugin's helpers now stop with the plugin

A plugin can start helper programs of its own, such as a watcher or a small server. When you removed, disabled or updated the plugin, attn stopped only the plugin itself. Its helpers ran on with nobody to stop them, holding memory, ports and files. The same happened when a plugin crashed or never connected in time.

Now the helpers stop too.

```mermaid
flowchart LR
  subgraph group["One plugin's process group"]
    P[plugin] --> H1[helper]
    P --> H2[helper]
  end
  R[removed, disabled, updated, timed out] -->|end the whole group| group
  P -->|exits on its own| S[attn ends what is left of the group]
```

**How it works.** attn already started each plugin at the head of its own process group, but ended only the head. It now ends the group. It does that before it collects the dead plugin's exit, because until then the system keeps the group's number reserved. Afterwards the number may belong to an unrelated program.

**What it does not cover.** A helper that deliberately leaves the group, as a program does that turns itself into a background service, still runs on. So does one whose plugin exits while attn itself is not running.
