Agents now wait in one of two queues. Runs of an automation with `join_queue: false`, and everything they delegate to, wait in the automations queue. Every other agent, including runs of automations that join the queue, waits in the queue as before.

- Cmd+Shift+J opens the automations queue's oldest turn, in both flows.
- In queue flow, Cmd+Shift+E walks the automations queue and then returns to the queue's oldest turn, or Home.
- Cmd+J and Home's follow stay with the queue.
- The automation form gains a "Runs join the queue" switch.

Seed `two-queues-membership-cmd-shift-j` (s-hr6eex), plot `automations-queue` (s-8nq8b0).

Live drive on Linux (Xvfb), from Home: Cmd+J, then Cmd+Shift+J, then Cmd+Shift+E through the automations queue and back to the queue, the form switch, and desktop flow:

![two queues drive](https://land-feed.caketroll.cloud/m/SolenesInc/attn/1f5e5b646f43ab874747bede087c01aa5b419d581b34207fa95cc194cd13e130.mp4)
