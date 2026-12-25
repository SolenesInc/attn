The browser scenarios wait until WebKit has hidden the page before they change it.

`native-browser` moves to another desktop, changes the page there and checks that a capture shows the change. attn takes the page off the screen at once, but WebKit tells the page that it is hidden up to 60 ms later. A run that looked in between failed with "the page is hidden when it changes". The scenario now waits for the page's own `visibilitychange` event.

Measured in the macOS VM, 60 desktop switches a run. The page still read as visible in 10 of 120 switches on main before the switch to the small Rune fork, and in 1 of 120 after it, so the race is older than the switch. With the wait it is 0 of 180.
