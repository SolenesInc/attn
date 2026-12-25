# A surface keeps what you typed last, and a refused pick goes back

A surface is a form or panel that a program or an agent describes and attn draws. Two things in it could show the wrong state while the program was still answering. Both are fixed, on the desktop and the phone.

**Newer typing stays.** Send "First" from a field that empties after sending, and type "Second" while the program answers. The program's "ok" used to erase "Second" on the desktop. Now "ok" empties the field only when nothing was typed since. A refusal still leaves the text alone.

**A refused pick goes back.** Pick Ochre where Teal was chosen, and the program refuses. attn showed the reason but kept Ochre selected, and the next form sent Ochre. Now Teal returns, with the reason under it, and the form sends Teal. The same holds when the outcome is unknown, for choices that take several picks, and in a form shown one step at a time. A choice that runs no action, like Green here, stays yours.

Before, with Ochre still selected after the refusal:

![Before: Ochre stays selected under "Ink unavailable"](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b0069deea50cfb15d4dcd3c3b6b9fd278036495cb202a6e8418037b946e0c601.png)

After, with Teal back and Green kept:

![After: Teal is selected again above "Ink unavailable"](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e7c5faee5464209b5850c55c60d581e0f87529d4217edaf8bec4bfe32d272aea.png)

## How it works

Each action a part of a surface starts now has a number, and a pick waits with that action until the program takes it.

```mermaid
stateDiagram-v2
  Accepted: Teal, taken by the program
  Waiting: Ochre shows, waits for the answer
  Taken: Ochre, taken by the program
  Accepted --> Waiting: pick Ochre
  Waiting --> Taken: ok
  Waiting --> Accepted: refused or unknown, with the reason
```

The number also protects a part that the program removes and adds again under the same name. An answer meant for the old part no longer empties the new one or ends its action.

Programs and agents change nothing: the messages between them and attn are the same.
