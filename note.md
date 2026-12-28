A rendered table's button for editing its markdown source now appears at the top right, only while the pointer is over the table. It is a code icon like the Copy button on a code block, with a tooltip, "Edit table as markdown".

Before, it was a "</> md" label drawn over the first column's header, at the top left. Two values were in each other's places in the call that positions it.

![before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/3d24a53827dcb2948cdb196e90a612ca38a7d60067d9be0dfe0bd782b3182b16.png)

At rest the header now holds only its own text.

![at rest](https://land-feed.caketroll.cloud/m/SolenesInc/attn/8ff75db84592321febbd5e3606b06179fa2722a60dea64e2e3b1a78641187aa0.png)

With the pointer on the button:

![pointer on the button](https://land-feed.caketroll.cloud/m/SolenesInc/attn/91c2e84f512b2037a6b8010405504cbf73e260786179642b5ba792a0c3b15098.png)

The line a document draws for `---` can be pressed to edit its source, and a screen reader now calls it "Edit divider". It had no name. That also stopped attn's screenshot tour, the run that draws every screen of the app offscreen, at the first document with a divider.

The "</> md" button in the toolbar shown while editing table cells is unchanged.
