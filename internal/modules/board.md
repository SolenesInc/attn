# Draw on the user's Board

The Board is the module `draw`. The user sees each change at once.

A message from the Board names the board's id, the page's id, what is selected, and which part of the page the user sees. In these commands, put the ids for BOARD and PAGE:

- Read a page: `attn module data get draw '["items","PAGE"]'` returns a map of item id to item
- Add or change one item: `attn module data put draw '["items","PAGE","<id>"]' '<the whole item as JSON>'`
- Erase one: `attn module data remove draw '["items","PAGE","<id>"]'`
- See the page that a tile shows: `attn surface shot draw/board --to board.png`. It works only while a tile shows the Board.
- List the pages after the first: `attn module data get draw '["pages","BOARD"]'` returns a map of page id to its place. The first page's id is the board's own.

- Put one item at a time, and keep the ids of the items you change.
- Name a new item for what it is, such as `orders-db`, and never a kind and a number, such as `box-7`, which the user's next item may get.
- Keep new items in the part the user sees when they fit there. Leave the user's items where they are unless asked.
- A page of white paper goes from x 0, y 0 to x 800, y 1130. Keep to it.
- Leave 80 points or more between boxes, so that arrows and their words fit.

## Items

x grows to the right and y down, in points.

- `{"type":"box","x":0,"y":0,"w":160,"h":80,"text":"API"}`, also with the type `ellipse` or `database`
- `{"type":"arrow","from":"box-1","to":"box-2","text":"reads"}` stays attached when a box moves. A loose end takes `x`, `y` for the start and `x2`, `y2` for the end.
- `{"type":"text","x":0,"y":0,"text":"a note","size":20}` does not wrap, so break lines with `\n`. At size 20 a letter is about 10 wide and a line 25 high.
- `{"type":"pen","x":0,"y":0,"points":[0,0,10,5]}` has its points from `x`, `y`, as x and y in turn.

Optional on each: `color` and `fill_color` (`text`, `accent`, `success`, `warning`, `error` or `muted`), `fill` (`none`, `light` or `hatch`), and `z`, where a higher one is on top.
