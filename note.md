The app's messages reach the daemon without a delay when it sends several in a row.

The app's connection to the daemon held small messages back until the one before was acknowledged, which takes up to 40 ms on Linux. The daemon already sent without that delay (`TCP_NODELAY`); the app now does too.

The daemon that the app's tests play against lacked it as well, so most tests waited two or three times for 40 ms. Twelve wire tests took 2.5 s one after another and take 1.2 s now, with the same CPU time (attn-linux, idle, three rounds). The suite has 2,327.

How to see it: not visible by eye in most places; an app start sends its first messages about 40 ms sooner.
