An app no longer ends up with an older list than the one the home last built.

Two things let that happen. When two changes overlapped, two goroutines each built and sent a list, and the older one could go out last. And when an app connected during a change, the newer list reached it before its first screen, which then overwrote it. An outpost just lost could go on showing as connected until the next change of its kind.

Now one goroutine at a time sends lists, and lists wait until a connecting app's first screen is out. No lock is held while a list is sent. Lists that several changes ask for in the meantime go out once, so an app gets the same number or fewer.

The trade-off: one slow list now delays the lists behind it.
