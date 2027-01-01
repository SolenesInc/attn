# The phone shows who started each agent that waits

With Queue v2 on, the Queue on your phone now shows each waiting agent under the agents that started it. It lists them in the same order as the desktop app. Before, the phone sorted by waiting time on its own, and you could not see what a question belonged to. With Queue v2 off, every screen stays as it was.

Look at C and D below. They wait, and the two agents above them only work. A and B are there so you know where the question comes from. The left picture is the design, the other two are the built screens.

![The queue as a tree](https://land-feed.caketroll.cloud/m/SolenesInc/attn/8aec89e4fd0140823b75c7ac55cc80ae37e6f6aa583daa9fc13a441856e2ea52.png)

Fold hides the agents above and leaves only the order. It is one setting for the profile, so folding on the phone also folds the desktop app, and the reverse. With several profiles paired, the phone asks which queue you mean.

![The queue folded](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e18727f557d8d06dd9b049721530a1f8ae59e20700478519b6c2a435f6a2e175.png)

## The chain of one agent

Tap the role of an agent, in the queue or in its chat, to see its chain: everyone above it and the other agents from the same start. Tap one to go there. Back brings you to where you were.

![The agent chain](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ffcef166d4459594276572a7a167cf72005d217813105cdfae52d7a7882e4b59.png)

Close agent closes only that one. The agents that it started stay open.

![The question before closing](https://land-feed.caketroll.cloud/m/SolenesInc/attn/79b8d935d8fdf582d53c2fa78025be9e51080aa1537e12421aaa7736725f8ef8.png)

A closed agent can be resumed from the phone.

![A closed agent](https://land-feed.caketroll.cloud/m/SolenesInc/attn/9a29d10a24e3dbe46d77bfdd0176415314e9bd1ccd50e929a279a98c8105e7bc.png)

The share sheet also names the agents above each one, and its search finds an agent by them. That helps when two agents have one name.

## Who decides what

The home computer decides the order, and which agent comes after the one you answer. The phone only draws it, and with several pairings it puts their lists together without mixing them.

```mermaid
flowchart LR
  H[Home computer] -->|agents, who started them, order, folded or not| P[Phone]
  P -->|fold, close, resume| H
  H -->|same order, same fold| D[Desktop app]
```

Say a planner starts a builder, then closes until the build is done. The builder asks you something. The home tells the phone that the planner is closed and sits above the builder, so the builder still shows in its place.

An older home that sends no order keeps today's queue on the phone.

## Not here yet

The pictures are the app's own screens drawn in a browser. Nobody has tried this on a real phone with touch, VoiceOver or TalkBack. That comes with the later check of the whole plan. Stopping one program of an agent, or moving it to the background, is not on the phone yet.
