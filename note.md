In Arrange mode (Cmd+Option+M), Up and Down now move the active tile up and down its stack, and every tile keeps its height. The palette's "Move tile up in stack" and "Move tile down in stack" do the same without the mode. At the stack's end, or alone in its column, the tile only nudges toward that edge (not under Reduce motion).

The daemon gets a new command, `desktop_move_in_stack`, because `desktop_move_leaf` within a column makes the moved tile and its anchor share the anchor's old height. `layouttree.MoveInStack` reorders the column and locks each split to reproduce every height; an automatic column stays automatic. Second child of the arrange plot (`s-3djyff`).

![Before: the tall shell at the bottom](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b58f3bc4cdbf74f420fdb81fa3ad6074246ea78f629f3c3c344be77e25524abe.png)
![After Up: it moved up with its height](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f6b7ee68171ca5fc1924c41f1a8335fa7438cef3f78c4ab13c70f86f9d3e72b2.png)
