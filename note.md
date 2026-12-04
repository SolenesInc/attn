Tables, pictures, diagrams and code in the asks sheet now take the ask's whole column instead of stopping at 980 pt, while its prose keeps the 620 pt measure. With the reference panel open, the question and the panel split the room the rail leaves evenly, the question never under 652, so a 1512 pt window looks as before and a 2560 pt one gives each about 1136.

`Sheet::measure` lost its wide cap, so no sheet can cap a wide block any more; `wide_blocks.rs` holds an ask, a question's context and an ask beside its panel to the reading rule.

Before and after on a 2560×1440 window:

![before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e4d511e4b863051131b995cbe26c99c6f253a293fd477f016cd510c45d0574a5.png)
![after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/80bac9b429514e223031c89fe4a66e71f2dca47faf23c36ddf83710936d01580.png)
![before, panel open](https://land-feed.caketroll.cloud/m/SolenesInc/attn/dbd587f979604396b11c5084184596a2199898b4709d4d7836ae91eb34e88cbd.png)
![after, panel open](https://land-feed.caketroll.cloud/m/SolenesInc/attn/51912b5cfd25d0fd36a6148983a9fe408039426b5f7ffb6fb3d45b979b2f829c.png)
