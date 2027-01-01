With "Queue v2" on, the list of what waits for you now holds open asks as well as agents. An agent is in the list once, whether it stopped, asked you something, or both. An ask whose agent has closed gets a row of its own.

The setting is off for everyone, and with it off every list is as it was. It is not in the Settings window yet, because its line there promises that an agent's asks are inside its tile, and that part comes next.

**Before:** an open question only showed as a number on the title bar's Asks button, in a place apart from the agents waiting for you. You had two lists to look after, and the same agent could be in both.

**Now:** one list, oldest first. In the picture, three things wait: an agent that stopped, an agent that is still working and has an open question, and a question with no agent left ("no agent · Faster builds", where "Faster builds" is the seed it was about). Click that last row and the question opens in the Asks dialog you know.

![The sidebar with one queue of three places](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ddb4f3e39bdf7eb0c9d76b80bf377a4ac9b51f452a4a8114d9f0f530bb83568e.png)

The sidebar drawn by attn's sessions module shows the same list:

![The module's sidebar with the same queue](https://land-feed.caketroll.cloud/m/SolenesInc/attn/7e689c2183fee663a81f2fe4fb9e92ad7a4a59c328d8686540d6c8b28129afc2.png)

The title bar's list does too. The Asks button stays in the title bar without a number, because the list already counts the questions:

![The title bar's list of what waits](https://land-feed.caketroll.cloud/m/SolenesInc/attn/520d7db2b3b90716bc626bd1582a0f73b42d444312f15618eed19a2d84c0f1a3.png)

## How it fits together

The home machine says, for each agent, since when it needs you and with which asks. That landed before this. The app adds the asks that no agent holds, puts both in one order, and every list reads that order.

```mermaid
flowchart LR
  H["Home: each agent, since when it needs you, with which asks"] --> Q["The app's queue, one order"]
  A["Open asks with no agent left"] --> Q
  Q --> S["Sidebar"]
  Q --> T["Title bar's list and count"]
  Q --> P["Palette"]
  Q --> M["Modules, such as the sessions sidebar and Home"]
```

Modules get the queue as data instead of working it out again, so a list drawn by a module cannot disagree with attn's own.

## When attn moves you on

Settling or closing an agent opens the next place in the queue, which can now be an ask. An ask that closes while you look at its agent leaves you where you are: the agent leaves the list, and your screen does not change.

Agents you snoozed take their asks out of the list with them, and bring them back when the snooze ends. Crew, bots and automation runs follow their own settings as before, except that an open ask puts them in the list until it is answered.
