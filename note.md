A module that draws in attn's title bar can now name attn's steps instead of copying their numbers.

When the window narrows, the title bar gives up its parts one by one: first the names in the waiting pill, then the critical notice, then the runs chip, and so on. Each of these steps has a number. A module's own screen joins that order with `attn.giveWay`. Until now its author had to copy attn's numbers out of the guide, and attn's own Sessions module did the same.

```diff
-local GATHERS, NO_DESKTOPS = 30, 50
+local GATHERS, NO_DESKTOPS = attn.barSteps.runs, attn.barSteps.desktops
```

The names are `names`, `critical`, `runs`, `profileName`, `desktops`, `shelf` and `pillWord`. Numbers still work, and a module can still put a step of its own between two of attn's, such as `attn.barSteps.runs + 5`.

The picture shows two test modules in the real app as the window narrows. The left one lists numbers, the right one lists names. Both take the same step each time. 35 is their own step, between two of attn's.

![Two test modules in the title bar at five window widths](https://land-feed.caketroll.cloud/m/SolenesInc/attn/aa7058f439d991a71f94b9ab01b07d3c7b62064024f88445c73d47fe00d38f16.png)

The home sends the Sessions module to the app, and that app can be older than the home. An app without these names would lose the whole Sessions bar, so the module keeps the two numbers for such an app.
