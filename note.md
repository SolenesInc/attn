A module's screen can now send a message to an agent, with a picture of itself, in one line of its script:

```luau
attn.run("agent.message", { id = agent, text = "add a database under this", picture = true })
```

Before, a board or any other module needed a Python program of its own, and you had to pair that program with attn before the first message went out. Now you press Send, and the agent gets your words and the picture.

![A board module after Send: the message went to the agent named Planner](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a1a3519871b6fc2efb894e8da6bdcdfd189a40a9c6aa4d65e966a9c5756c83c1.png)

The agent's message says which module it came from, so the agent knows where to look. attn writes that name itself; a program that you paired cannot claim to be a module.

![The agent's conversation: "Message from the user, sent from the module Board."](https://land-feed.caketroll.cloud/m/SolenesInc/attn/764c393a8cb93826c1b1b1d4e528efb672459ef8e40b37f9b9478059b781c4be.png)

This is the picture the agent opens: the tile as it was at the press.

![The picture that came with the message](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c290325c7c38253dfeaf4a6e1e6aec57fb2a9bd019f863c9ba5071019cceb66a.png)

**Only your own press sends.** The message goes out as your words, so attn sends it only while it handles your click or key, on a screen you can see. A timer, code that waited after the press, an agent that presses the button for you, and a screen out of view are each refused with a reason.

![An agent pressed Send through attn, and the board shows why nothing was sent](https://land-feed.caketroll.cloud/m/SolenesInc/attn/0b5127903adf1033f6f10e40a3025e84d789b450c6f3fe0be8e49d128fbd206c.png)

```mermaid
flowchart LR
  press["Your click or key"] --> screen["Module's screen"]
  other["Timer, agent's press, unseen screen"] --> screen
  screen -->|yours| send["attn's window adds the picture and the module's name"]
  screen -->|not yours| no["Refused, with a reason"]
  send --> agent["The agent's conversation"]
```

The message travels the same way as Quick Capture, so it waits for the agent and survives a restart. Quick Capture, `attn send` from a paired program and the phone's share sheet keep their own first line, also for messages saved before this change.

Two limits. A drawing area reports pointer movement rather than presses, so a Send button drawn on a canvas does not count: use a real button. And it works in the desktop app only; the phone refuses it.
