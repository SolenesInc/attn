# A full page of the Board no longer stops it

attn stops a screen that draws more than 50,000 points or takes more than 8 MB.
The Board, which has had pages since
[55dd99d](https://github.com/SolenesInc/attn/commit/55dd99da90), could go past
that in three ways:

- turning from a nearly full page to one with a long note
- erasing, moving or selecting much of a nearly full page
- moving a whole page of handwriting a few times

It now weighs an item before it draws it, moves more than 300 items as one box,
and saves what changed a part at a time. Six moves in a row of a page of 2,800
strokes peak at about 6.7 MB, and stay within the 12 ms a handler may take.

Three faults in saving are gone too: a change sent again after a lost
connection could replace a newer one, a stroke whose move was refused vanished,
and a move could undo a color that an agent had just given.

Any module screen now finishes what it was saving when it is hidden: for 10
seconds, each change that is saved gives it a turn. A hidden screen that saves
nothing still runs nothing.

The Board is experimental and off by default.
