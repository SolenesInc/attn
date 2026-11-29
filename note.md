In queue flow with the sidebar hidden, the waiting pill no longer draws its count and crumbs over the title bar's tools and the critical notification. A `Button::whole()` let only its outer box shrink: the rows inside kept the crumbs' full width and spilled out of it. Now the rows follow the box, and the crumbs cut short inside the pill.

Before:

![before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/de4ac13ec6905480ef26ea1677f32f2482d82c9f638d4397d87d8a3b28b985b0.png)

After:

![after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/905a5093b8746f511a2287a674e70b7e1eb768ac71eefb89dba46eb9d2c8fc8e.png)
