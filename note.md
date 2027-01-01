With the experimental Queue v2 on, the desktop shows each waiting agent under the agents that started it. With Queue v2 off, as it is for everyone by default, the queue keeps today's order and looks.

Until now the desktop sorted the queue itself and showed waiting agents as one flat list. When one agent had started several others, you could not see which of them belonged together. The home now decides the order, and the desktop follows it, so the desktop and the phone agree on what comes next.

Look at the left side: "queue-worker" waits under "queue-a", which needs nothing and is there only to show where the worker comes from.

![The sidebar with an agent under the one that started it](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2e077f3ad7d620f71899abeac87290b9467e077da795394ed5b9ee95f95b1bbb.png)

"Fold" above the list leaves only the agents that wait, and "Expand" brings the others back. The profile keeps the choice, on its phones too.

![The same list folded](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e727341b7b6597507f8fa5a6596b31674de462c22927037f484ed67e6a571a2e.png)

Two lists of agents became one. Cmd+K searches all agents, also by role and by the name of an agent above them, and shows where the highlighted agent comes from. With the sidebar hidden, it opens under the waiting count. The separate agent list loses its default shortcut while Queue v2 is on. You can set one again.

![A search for queue-a also finds the agent it started](https://land-feed.caketroll.cloud/m/SolenesInc/attn/44da1972233255225aca985c2fafecb3ca15584595371d3ff147ff0d30fe2643.png)

```mermaid
flowchart LR
  home[Home daemon] -->|order of the queue, who started whom| app[Desktop app]
  home -->|the same order| phone[Phone]
  app --> native[Sidebar and Home]
  app -->|queue_tree| module[Sessions module]
  app --> picker[Cmd+K list]
```

Two things changed for everyone. Stop in a chat now names the run that the chat shows, so a late press cannot end a newer run. And the desktop says "agent chain" where it said "delegation chain", as the phone does.

Modules can draw the same tree. This is module API 5, and phones need Home Gateway API 68 to draw a module that asks for it.

Stopping one program, or moving it to the background, has no button yet. Those come in a later landing.
