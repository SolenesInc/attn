A profile can now have its own instructions for its agents. Until now, a rule you wrote in your general file, such as `~/.claude/CLAUDE.md`, reached every agent in every profile, so a rule for work also held for personal projects.

Open **Settings → Profiles** and pick **Own for this profile** under **Instructions**. What you write there goes to every agent attn starts in that profile: terminals, chats, delegates, crew, automations and bots, also on an outpost. Agents in other profiles are not given it. The file path stands above the text, because the same text is a plain Markdown file that you can edit anywhere.

![The Profiles page with a profile's own instructions](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d8a24347d5046d554ee19ecdf3856928d4a4482db028dca65bb1bd342255ae24.png)

The text adds to the general file and wins where the two conflict. For example, with a general rule against merging at night and the profile text above, an agent of that profile may merge a personal project at 02:00.

```mermaid
flowchart LR
  G[General file] --> A[Agent in this profile]
  P["Profile's instructions"] -->|added at launch, wins on conflict| A
  G --> B[Agent in another profile]
```

New agents read the text when they start, and running chats read a change with the next message. A Claude terminal reads it after a reload. An outpost reads its own synced copy of the file, and the home tells it which profiles have the switch on.

attn sends at most the first 8 KB, because every agent pays for the text at every start. Settings warns you when the text is longer. Nothing changes for a profile until you turn the switch on, and turning it off keeps the text.
