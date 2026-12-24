# A tile's window starts clean when it is used again

When you pop a tile out, attn gives it a window. When the tile goes back, attn hides that window and uses it again for the next tile you pop out. The window kept some of what the last tile had open. If you had asked to merge a pull request and then put the tile back, the next tile you popped out showed "Merge PR #12?" on top, even in another profile, and pressing Merge merged it. An open harness menu or rename field was worse to notice: nothing showed, but the window took no clicks.

Now the next tile starts with nothing open. Here a module's tile asks to merge PR #12:

![A merge confirmation open in a tile's own window](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e52a3dd2fa98ea94ddf17f869d80ba358d9b2a42b2f71bab2977c2b381dc04b4.png)

The tile goes back to its desktop, and a document pops out into the same window. No question is left, and nothing was merged:

![The same window showing only the document](https://land-feed.caketroll.cloud/m/SolenesInc/attn/daaf0ff20f3fcdd1a9626677f761d61e3bda5a4852939de247f10c671ac0b731.png)

The merge question, the snooze menu, the harness menu, the rename field and the question before removing a bot now live in the part of the window's state that attn replaces whole each time the window changes tiles. A menu added there later is cleared without anyone having to remember it.

A chat that got such a window right after a profile switch could also stay at "Opening the chat…" until something else in attn changed. It opens at once now.

## Two commands of module screens open where you can see them

A module screen can ask attn to move an agent to another desktop (`desktop.moveTo`) or to show a crew member's details (`crew.details`). Only the main window can draw those two panels. From a tile or chat in a window of its own, nothing showed, and some shortcuts stopped working in that window. They open in the main window now, which comes back if you had closed it:

![The list of desktops in the main window, asked for from the window on the right](https://land-feed.caketroll.cloud/m/SolenesInc/attn/906ae5c3c9619ead903cf43c914dc1bb205c31608cbbc26d8fb5b4e7083d7c8c.png)

When an agent presses such a button in a tile you are not looking at, attn refuses, as it does for its other menus, instead of opening the panel over your work.
