# A link pressed in an ask stays in that ask

When you press a link in an ask, what it leads to now opens as a tab beside the question. Before, a log or a code file opened as a tile on the desktop: Asks closed, and you had to find your way back to the question. Now the question, and an answer you were halfway through, stay where they are.

In the clip, one ask links a document, a log, a code file on another machine and a bot. Watch the answer on the left. It is started first, each link is opened in turn, a line is typed into the code file and saved on that machine, and the answer is finished and sent. Asks never closes.

![One ask with four links, answered at the end](https://land-feed.caketroll.cloud/m/SolenesInc/attn/0a8e90d44112f9d1dc7230162ddfe12d60c20eac002bd5c450460bd811692e35.mp4)

## How it decides

Every link now carries where it was pressed. One place reads that and picks where the thing opens. Before, about a dozen openers each asked whether Asks was on the screen, and some closed it.

```mermaid
flowchart LR
  ask["a link in an ask"] --> place
  tab["a link in a tab beside the ask"] --> place
  tile["a link in a tile, a chat or a terminal"] --> place
  place{"where was it pressed?"}
  place -- "in an ask" --> panel["a tab beside that ask"]
  place -- "anywhere else" --> desktop["a tile on the desktop"]
```

The place is kept while a file is on its way from another machine. If you go to another ask in the meantime, the file still becomes a tab of the ask you pressed it in. If that ask has closed, nothing opens.

Pictures still open in the gallery over the ask. A file attn cannot show, such as a PDF, still opens in its own app. An agent's or a bot's name shows its card, and going to the agent from the card leaves Asks, because then you chose to.

## Text and code beside the ask

A text or code file opens in the editor a tile has, at the line the link names, and saves by itself on the machine it is on. The keyboard goes into the text. Escape gives it back to the question instead of closing Asks. Text that could not be saved is still there after you change tabs, change asks, or close the tab and open the link again.

A tab reads its file again when it comes back in sight. It does not follow changes on disk while you look at it. If the file changed underneath an edit, the save says so, as in a tile.

## Move to desktop

Every tab now has **Move to desktop**, which only terminals had. It makes a tile of the tab and goes to it. Text that is not saved yet goes along. If the tile cannot be made, the text is back beside its ask.

One difference stays: moving a terminal leaves you in Asks, as before, while moving anything else takes you to the new tile.

## Not in this landing

A module's screen, such as a table for a CSV file, still opens on the desktop. It comes to the ask's panel next. The guide, the glossary and the changelog follow in a separate landing, once their words are agreed.
