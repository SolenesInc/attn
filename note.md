An agent that looks at another agent now sees every seed that agent holds.

Before, `attn agent list` and `attn agent peek` named no seeds at all. `attn list` gave one, `seed_id`, which is the seed the session was sent to when it started. A reader took it for the seeds the agent holds, and told the user that an agent held none while the app showed one.

All three now answer with `tended_seeds`: the growing seeds whose tender is that session. An agent that holds none gets an empty list, so "none" is an answer and not a gap to guess about. `seed_id` keeps its name and its meaning, because modules read it.

```
$ attn agent list
ID         NAME   AGENT   MEMBER  PROFILE  STATE  TURN  SEEDS
ag-encnnw  sug    claude  -       Default  idle   owed  s-0ecm6z s-bd6n7r

$ attn agent peek ag-encnnw
session ag-encnnw (claude) — sug
state: idle (program_settled) since 21:34:02
holds seeds:
  s-0ecm6z  Round the totals
  s-bd6n7r  Add a discount field
```

The answer comes from the seeds, as it does in the app's header, so it is right for a crew member, who holds a seed across sessions, and for an agent on another machine:

```mermaid
flowchart LR
  seeds[Growing seeds and their tenders] --> held[Which session holds which seeds]
  held --> list[attn list]
  held --> agents[attn agent list]
  held --> peek[attn agent peek]
  held --> presence[attn presence]
```

With 3,005 seeds in a test garden, each command took 3 to 6 ms, about 1 to 4 ms of it above starting the CLI.

The second change is in what peek says about a Claude terminal's message box. Claude Code puts a suggestion there for the next prompt, and nobody typed it. Peek promises to say so, but Claude Code 2.1.358 stopped drawing its cursor block on the first letter, which is what attn looked for. Every suggestion then read as a draft that someone typed. Peek now recognizes both ways of drawing: the text is dim, and a typed draft never is.

```
composer: the text on the ❯ line is Claude's suggestion, not typed by the user
```
