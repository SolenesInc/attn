An agent that changes the message inbox or the command palette can now check the whole feature with one command, in about 10 seconds for the inbox and 40 for the palette. Before, it read a long page of instructions and did each step by hand.

attn's product map is the set of files that tells an agent every way into a feature and how to try it on a test copy of attn. The files had grown to 1.2 MB of prose, too long for a person and slow for an agent. In a trial with eight planted faults, agents with the old files found seven, in 5 to 8 minutes each. Agents with short cards and checks that run found all eight, in 3 to 4 minutes.

So a feature is now two files. The card says what a person or agent cannot learn from `--help` or from trying it: the ways in, what differs between flows, and the traps. The checks file holds named checks that press the real keys in the real app and read what it shows.

```mermaid
flowchart LR
  card["Card: palette.md<br/>ways in, differences, traps"] --> page["One searchable page<br/>for people"]
  checks["Checks: palette.drive"] --> page
  checks --> drive["drive palette"]
  drive --> app["A test copy of attn"]
  app --> result["✓ or ✗ for each check"]
```

This is a check that caught a planted fault, in which the palette no longer finds an agent by the first part of its id. The other 16 checks passed:

```text
$ drive palette
  ✓ Typing narrows the list, and Enter goes to the agent  (1209 ms)
  ✗ The start of an agent's id finds it, in its short and its full form  (6923 ms)
      palette.count is not named: 1 of *
```

People get the map as one page with search. Cards name a shortcut by what it does, and the page fills in the keys for macOS or Linux from attn's own key table, so a changed key needs no edit to a card:

![The product map page, open on the Palette card](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c25e854ceef0b99ce7bd87db4dd3df28fbbf77a490e6ba48a14e141bbf822f28.png)

The inbox card is a third of its old length and the palette card about a quarter. A card leaves out source paths and lists of tests, because those changed most often and a search finds them. The other 43 features keep their old files for now. Desktops, the sidebar and harnesses come next, and the user judges those five before any more change.

Editing a check or a card no longer makes an installed test copy count as out of date, because no build reads those files.
