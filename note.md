attn's own Go version of the Claude Agent SDK can now answer what `/stats` shows, without starting Claude Code: sessions, messages, tokens for each model, streaks and the busiest hour, each by local day. Nothing in attn uses it yet, so nothing in the app changes.

Two sources make up the answer:

```mermaid
flowchart LR
  T["Transcripts still on disk"] --> C["Count what was written since"]
  S["Totals that /stats saved"] -->|"every day up to the last one"| A["Answer"]
  C -->|"the days after it"| A
```

Claude Code deletes old transcripts. The totals that `/stats` saves are then the only record of those days, so counting transcripts alone would come out too low. One test case holds a totals file that Claude Code really wrote, for eight made-up sessions of which seven were then deleted. The answer still counts all eight.

An answer is written to a transcript in several lines, and a resumed or forked session can hold it again. Its tokens count once, however often it appears.

The function reads every transcript written since the saved totals, so it takes seconds on a large history. Its description says so, to keep a later caller from waiting on it.

How we know it is right: 50 made-up cases hold the real SDK's answers, and attn's version must give the same ones. 150,000 random transcript folders gave the same answers from both too. It differs only on data that no Claude Code writes, such as dates in another format, and [the contract page](https://github.com/SolenesInc/attn/blob/main/docs/internal/sdk-contract/transcripts.md) lists those.
