# Found conversations read at a glance

When you search for something that was said, each conversation now shows its title, its age, who spoke, and the part of the message that has your words. That part looks as it does in the message: a table row keeps its header, code stays code, a list item keeps its bullet. Your words have a gold mark.

Before, each result had a line of up to seven facts, such as matches, machine, profile and branch, and then the message as raw Markdown:

```text
2 matches · 2d · claude · oma · Default · ~/projects/tidepool · main
| Change | What gets better | Cost | |---|---|---| | Say it clearly | `tide status` shows…
```

⌘K shows the best three. It keeps room for three of the tallest rows, so results that arrive do not move the last row or the highlight:

![The palette with an agent found by name and three found conversations](https://land-feed.caketroll.cloud/m/SolenesInc/attn/32846907a3a7ed6401355b48784b1ddeb6dfa19fbf1876d432f51c1f3f461333.png)

Sessions shows the same rows, here one of each kind of text. The facts moved to one line above the open conversation:

![Sessions with a row for prose, a link, code, a heading, bold, a list item, a table and a long message](https://land-feed.caketroll.cloud/m/SolenesInc/attn/0bdae961a3403d1e2fc2d8f3e730e877f0866211772649ef91e0f32da2ff9d02.png)

The same in light, in a narrow window:

![Sessions in a narrow window, in light](https://land-feed.caketroll.cloud/m/SolenesInc/attn/fe094c08fc76c4bf3f5423dae7374bc188c54de069b681ad12c8af3919a34b8c.png)

To find the part, attn reads the message's blocks and takes the one with the most of your words, the first when several tie. A cut of 64 words loses the structure, so the app now gets the whole best message. Agents and `attn session search` still get the 64 words.

```mermaid
flowchart LR
  S[Saved messages] -->|whole best message| A[App]
  S -->|64 words| C[Command line and agents]
  A --> B[Block with the most searched words]
  B --> K[Row in ⌘K]
  B --> L[Row in Sessions]
```

Whole messages cost little. In Sessions, 60 conversations whose best messages are very long came about 20 ms later than 60 with typical ones, and ⌘K showed no measurable difference.

All of this stays behind the experimental conversation search setting.
