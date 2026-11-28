Clicking a row in a view runs the row's `press:` again, as Enter does. Home's Sessions, asks and Pull requests tiles draw through the generic view renderer since 3a5d75972, which never attached the press, so a click on a session, an ask or a pull request opened nothing. The click now runs the same row-scoped press the row's controls use. A control inside the row still runs only its own command.

Clicking a session row, an asks row and a pull request row on a non-production instance under Xvfb (the xdg-open shim logged `https://mock.github.local/northwind/atlas/pull/396`):

![Clicking each kind of row](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c5c6c06b0bc52bc5336434851e1964d84b9adb43d94f3d67d1d9724b6c7ae8a9.gif)
