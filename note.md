When an agent writes an ask that attn can't accept, attn now says plainly that the ask is wrong. Before, a mistake in the ask's markdown or images came back as an unclassified error, the same answer an agent gets when something inside attn breaks.

For example, an ask with a shell block that doesn't say which machine it runs on:

```text
before  $ attn ask        exit 1, "unclassified"
after   $ attn ask        exit 2, "usage"

ask: line 1: say where this sh block runs, after its language: ```sh <machine>:<folder>; machines: ...
```

The message itself is the same. What changes is the code, the exit status and, for agents that call attn's tools, a reminder of what the command takes. This covers mistakes in question blocks, shell blocks and links, images that are missing, unreadable, not files or too large, and images named by a relative path when the asker has no folder.

These are the first 22 commands (asks, documents and pull requests) to move to a stricter way of failing. A command there can no longer return a bare piece of text as its error. It has to pick a code from a fixed list, or say that something inside attn failed. The other commands still use the old way, and a checked-in list of them can only shrink: it goes from 251 to 229.

We compared 38 refusals before and after. Only the 11 ask mistakes changed, and no message text did.

Ticking a checklist item from the phone works as before, but the code moved. The garden, which owns seeds, now checks that the text hasn't changed, finds the item, saves it and updates an open document. The phone's side only finds the seed and passes on the result.
