Browser tiles no longer flash white (or gray in dark mode) while a page loads. Each tab's web view stays transparent over its tile until WebKit's first meaningful paint or the end of the load, so attn's own tile background shows until the page draws. Pages that rely on the default white background still render white once loaded.

Before, while loading after a desktop switch:
![before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/77a5006dd85b2f48602004d49458dba983ef72396d5f002e952927660266e48a.png)

After, while loading:
![after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ac06babed81e8bf118d98f079a3796a417104e7af5da3becc0fe6ddfb33f0f25.png)
