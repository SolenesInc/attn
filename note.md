# Terminal and Note are choices in the launcher again

Note had become a small hint at the end of the launcher's footer, and Victor
could not find it. Terminal and Note are now rows under the harnesses in the
left pane. The pane always marks what Enter will start.

Before, Note was only the hint at the end of the footer:

![Before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b1574d9605a20428116e42ba36f503a2dad78f52d0b3b6ccb27b64735afa7d75.png)

Now both are rows with their keys, and the footer hint is gone:

![After](https://land-feed.caketroll.cloud/m/SolenesInc/attn/9f894bb54a59648cda0d32f6b8a33a960a834db780f3f1e71d0fc0b627c12d66.png)

Before, ⌥T picked a terminal and nothing in the left pane showed it:

![Terminal picked, before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/90437f27a7ff56579726d3027c579b27ffc0875b42f4c21616b03e0b2b30cfd4.png)

Now its row is marked:

![Terminal picked, after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c8a0f6851ec26ec4e248a46474eb28c31e945bb945b7a24640dba0e7fe56a4ba.png)

With Note picked, you type the title on the right. Pick a harness or press its
key to go back:

![Note picked](https://land-feed.caketroll.cloud/m/SolenesInc/attn/60c213b69b5274e098f24b256e7f680bea4e07f72b7ebe9bb470d343bedf8554.png)

This also fixes a bug. If you pressed ⌥N while choosing a clone or a worktree,
the title you typed next disappeared into that hidden step. Picking Note now
leaves the step first.

The pictures use test data, so the harnesses have placeholder icons, and the
pictures taken before the change list two more harnesses.
