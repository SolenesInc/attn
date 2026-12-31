# An idle Claude chat no longer counts "Working for …" after a model change

Pick another model while a Claude chat works, and attn changes the model as soon as the run ends. Until now the chat then started counting "Working for …" again, although its agent was idle, and the next real run counted from that wrong moment too. Now the chat rests, and the next run counts from its own message. The phone draws the same state, so it gets the same fix.

Claude Code confirms a model change with a line of its own, "Set model to …", which looks like the output of a command. attn kept that line as a reply of the agent. A reply after the end of a run looked like the start of a new run, and nothing ever ended that one.

```mermaid
%%{init: {"theme":"base","themeVariables":{"darkMode":true,"background":"#1e1e2e","fontFamily":"Inter, system-ui, sans-serif","primaryColor":"#313244","primaryTextColor":"#cdd6f4","primaryBorderColor":"#585b70","secondaryColor":"#45475a","tertiaryColor":"#181825","mainBkg":"#313244","nodeBorder":"#585b70","textColor":"#cdd6f4","lineColor":"#7f849c","edgeLabelBackground":"#1e1e2e","clusterBkg":"#181825","clusterBorder":"#45475a"},"themeCSS":"marker circle{fill:#1e1e2e;stroke:#7f849c}"}}%%
sequenceDiagram
  participant P as Person
  participant A as attn
  participant C as Claude Code
  P->>A: picks another model during a run
  C->>A: the run ends
  A->>C: change the model
  C->>A: "Set model to …"
  Note over A: before: a reply, so a new run<br/>now: left out
  C->>A: done
```

attn leaves the line out only while it waits for a change that it asked for itself. The chat already has a line that says who switched the model. The output of a command that a person types still shows.

The same steps in a made-up chat, a few seconds after a run ended with a model picked during it. Look above the message box. Before, the agent is idle and the chat still counts:

![Before: an idle chat says Working for 10s](https://land-feed.caketroll.cloud/m/SolenesInc/attn/4f1dba70c5e74d0112754825641b06bc79553873f76f796e42d9099be7a6ae2b.png)

After, the chat rests:

![After: the idle chat shows no working line](https://land-feed.caketroll.cloud/m/SolenesInc/attn/483e813fcfcf49b70f2ff50accfd91a8bca53546943d9fdabebb52c1e81b300c.png)

A run that really works still shows its own time:

![After: the next run says Working for 7s](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2aed356ca03e173207d522090757cc9f69fca76369a9e6351e126a04e1753474.png)
