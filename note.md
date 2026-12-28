On a very wide tile, the tables, diagrams, pictures and code of a document took all of it, far wider than its text. You can now hold them to a width: **Settings → Appearance → Documents → Table, diagram, picture and code width**, with Narrow (800), Medium (1200), Wide (1600), Full, or a number of points from 320 to 4000. Full is the default, so nobody's documents change.

Before, and still at Full: every wide block takes the tile.

![A document at Full](https://land-feed.caketroll.cloud/m/SolenesInc/attn/5749774c79eda00133f8518b5a39bb83563472b2705412cb61dd6abbdf6c09a2.png)

At Medium, the same blocks run 1200 points at most, centred on the text:

![The same document at Medium](https://land-feed.caketroll.cloud/m/SolenesInc/attn/762447599e2bc2d98f3c5c71c43260ecfd59c39dd5efcdba7fbefe51e07f01e5.png)

It applies at once, while you read and while you edit, in markdown files, notes, seeds, asks and reviews, and the paragraph at the top of the tile stays there. Wide code scrolls sideways inside its block, a diagram is laid out again for the room it has, and a small picture keeps its size. The blocks are never narrower than the text: 320 gives them the text's 560.

![The setting](https://land-feed.caketroll.cloud/m/SolenesInc/attn/294a52b66e50e0147147104da4c8e56dc75142df519f431c694f67005a4ed8eb.png)

This replaces the Text width setting that landed earlier today and was never released. It limited the text, when what ran too wide was everything else. Text is back at a fixed 560 points, in block documents (`.attndoc`) too, which do not follow the new setting because they have a wide layout of their own. A value left under `document_width` is ignored.

A review document now also holds its place when its content above changes height, as other documents already did.
