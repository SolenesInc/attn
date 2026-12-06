Scripted tiles: a script that is edited or restarted now hears its tile's box again. Before, the new script never got `changed("box")`, so a canvas it drew stayed blank until the tile was resized. Before the fix, an edited latency chart's canvas stayed blank; after it, the edited script draws as the first did:

![before: blank canvas after an edit](https://land-feed.caketroll.cloud/m/SolenesInc/attn/0249ef86a7c7bfe8401946e14cededb72f50dbb8482999be60a2a5e19ba5b221.png)
![after: the edited script draws](https://land-feed.caketroll.cloud/m/SolenesInc/attn/cfddd2f1c3e16ff1a274ec34ad39fbdc4a22bbda002c0c11573bd9d7d62223b2.png)

Covered by the wire test `views::scripts::an_edited_script_hears_its_tiles_box_and_draws_as_the_first_did`.
