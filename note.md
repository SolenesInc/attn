# Start a note in one step and write it with an agent

You can now start a Notebook note from **New agent**. Press ⌥N (Alt+N on Linux) or ⌥⌘W, type a title and press Enter. The note is written to `writing-inbox/<title>.md` and opens in the live editor beside the agent you were on. Tab picks another folder. A title that names an existing note opens that note instead.

Each live note names its agent in the status line. **Comment**, or ⌥⌘/, on a selection sends that comment to the agent as one message. ⌥⌘T picks another agent. When the agent asks the user to write something, it puts a draft in `writing-inbox/` and runs `attn open`, which opens a Notebook `.md` in the live editor bound to that agent.

```mermaid
flowchart LR
  L[New agent → Note] -->|fs_write, create only| F[writing-inbox/title.md]
  A[agent: attn open] --> E
  F --> E[live editor beside the agent]
  E -->|Comment| S[markdown_annotations_submit → agent]
```

A comment is sent the way a markdown tile's Send sends: the whole draft, not `only_ids`, which the daemon reads as review questions. A comment held while the agent waits on an approval stays in its bar, and sending it again replaces the held mark.

This landing also fixes the spacer under a long note: it no longer sits on top of a margin card that hangs past the note's end. A user's click already reached the card, but the scenario harness saw the press land on the spacer, so `native-notebook-refine` failed on main.

![A note from New agent, written and commented with an agent](https://land-feed.caketroll.cloud/m/SolenesInc/attn/0182adfe5e26223cff51f1c630128a0e83575664066dba9200cee1a770004104.gif)

![The note open beside its agent](https://land-feed.caketroll.cloud/m/SolenesInc/attn/8a5e44719fdd5c9bad70fedae79da35ce71c19f582acae89d105f2191170a3f8.png)
