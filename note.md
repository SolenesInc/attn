# Agents in a terminal link the agents and seeds they name

When an agent in a terminal tells you about another agent or a seed, it now writes the name or the title as a link. Before, it wrote a slug and an id, and left you to match them to something.

The same request to Codex, with the old and the new instruction:

```text
before  Heron finished `fix-checkout-total` (`s-p37nes`), the seed about line-by-line
        rounding putting the checkout total a cent off.

after   [Heron](http://attn.localhost/#session/774861bd-75c1-4753-ac41-2cc48bdbfe0b) finished
        the seed about the [checkout total being a cent off](http://attn.localhost/#seed/s-j3brtm).
```

The terminal program hides the address and shows only the words. Pressing them opens the agent or the seed inside attn. The address goes to no browser and no network.

```mermaid
flowchart LR
  A[Agent writes a Markdown link] --> B[Claude Code, Codex or OpenCode shows only the words]
  B --> C[You press the words]
  C --> D[attn opens the agent or the seed]
```

Only the instruction for terminals changed. Agents in a chat already had their own rule for links, and a bot's workers keep theirs.

We ran four short tasks once each, with the old and the new instruction, on Claude Sonnet 5.5 and Codex with GPT-6.2 Sol. With the old one, no agent wrote a link. With the new one, agents wrote 17, and every one has an address that attn can open. Tasks passed went from 2 of 8 to 6 of 8. One run of each shows the direction, not a rate. In one of the two failures, Claude named an agent and a seed without linking them. In the other, it linked every name and also printed an id, to tell apart two seeds with the same title.

A session link needs the agent's full id. The tables of the `attn` command print a short one, which does not open. The one Codex run that read from the command linked the full id. Claude's run of that task wrote no link, so it does not show what Claude would do there.

The guide also says more exactly what copying a selection from a terminal gives: selecting an id copies its text as printed, `ag-` included.
