Two gaps from the views walkthrough, behind `views_enabled`.

**Home keeps its attn/Sessions split.** Every desktop write rebalances splits whose ratio isn't locked, so Home's first column (attn above Sessions at 0.32) went to 0.5 on the first edit, including "Put Home back to its default". `HomeTree` now locks that ratio, so putting Home back gives exactly Home's starting layout. A Home saved before this change keeps its unlocked split until the user puts it back once.

**Sessions rows carry `folder` and `branch`.** A view can now show where each session works, such as "add the branch under each session's name". The two fields add about 1 KB to the set and leave the reshape cost unchanged (p50 2.32 ms on main and 2.34 ms here, same machine and garden).

![Home after Put Home back to its default, with the Sessions view showing folder and branch](https://land-feed.caketroll.cloud/m/SolenesInc/attn/407a44692269b544e8fd73dea6b85079b7e54caea98fd629db436831bf78024b.png)
![Sessions view with each session's folder and branch](https://land-feed.caketroll.cloud/m/SolenesInc/attn/84c8f1f779c52be728df19df133777a5de6fe8d2046dec4186971c69cffb8359.png)
