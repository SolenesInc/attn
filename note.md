# The test of a garden change during a profile switch no longer counts changes sent before the switch

`TestGardenPushUnchangedDuringAProfileSwitchDoesNotLeakTheProfileLeft` failed about 3 times in 100 on main. Each planted seed sends the app several garden changes, and the test took its baseline before the switch, so one that arrived late looked like a leak. No change of attn's behavior.

Before the start reads (5fde7a7b66) it failed 0 times in 200, after them 6 in 200: the timing moved, and the test depended on it.

Checked: 0 failures in 300 runs. With a daemon that does send the profile left, 20 of 20 fail.
