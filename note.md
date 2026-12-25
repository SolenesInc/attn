A module's screen is no longer stopped because the computer is busy.

attn stops a module's script that runs too long, so that a script with an endless loop cannot freeze the window. It measured that in two ways: the processor time the script used, and the time that passed on the clock. A screen had 8 ms of processor time, and 160 ms on the clock.

The second limit stopped screens that had done nothing wrong. On a busy computer the app may wait that long for its turn on a processor. The person then saw "Stopped drawing" where the screen had been, and if they were typing in a field, the rest of what they typed went nowhere.

Now only the processor time counts. A loop that never ends uses processor time, so it is still stopped as before.

One test types into the Bots page's routine form. It ran 320 times on the old code and 320 times on the new, side by side on a loaded machine:

| | Old | New |
|---|---|---|
| Screens stopped by the clock | 2 | 0 |
| Runs that lost typed text | 1 | 0 |

The two stopped screens had used 0.6 ms of processor time in 388 ms, and 0.9 ms in 174 ms.

The same rule holds for every script host built on attn's Luau crate, whose own limit is 250 ms: it no longer stops a script after 5 seconds on the clock. A thread whose processor time cannot be read, such as on Windows on ARM, is still measured by the clock.
