`attn module apply` and `attn module edit` are gone. An agent on any machine now changes a module by pulling a copy, changing it and pushing it back:

```mermaid
flowchart LR
  pull["attn module pull"] --> change["change the copy"] --> push["attn module push"] --> open["attn module open"] --> look["surface shot / press"]
  push -- "problems: nothing changes" --> change
```

A push is one version and one undo, so the person never sees a half-done step. The person can still edit the module's own folder at the home, and each save there runs.

The module guide teaches these steps and is shorter in the parts that commands already say themselves. `attn module programs` now prints the path of each program's log, which the guides sent agents to that command for. Modules stay behind the experimental setting `modules_enabled`.
