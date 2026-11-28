Five fixes to the home move's fix shell and Chief button (seed s-54wypx):

- **The Chief button** now asks the selected profile's Chief. Before, it named `chief`, which the daemon refuses in a second profile, whose Chief is `chief-2`.
- **A move** now settles the fix shells of passing checks before it fences and snapshots the home. Before, a shell whose cause was fixed elsewhere could ride the snapshot onto the new home, held and hidden for good.
- **Close or Cancel** on a fix shell that is still starting now ends it once the home binds it. Before, the unregister was lost and the shell ran unseen.
- **Keyboard**: the fix shell lets go of the keys when focus moves to another control, and takes them back when the window returns.
- **Refusals**: a refused spawn is forgotten at the next check run, so it no longer shows under a later machine's check.

F1 and F4 are proven by wire tests against the real app, and F2 by the home-move stack test. A live run needs a dial-in pair or a Mac home, which no recipe sets up yet.
