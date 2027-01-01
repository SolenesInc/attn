The app's tests in the nightly Mac run now start at once. Since 31 December they waited until the debug daemon was built, although only their last step uses it.

| Night of 1 January, UTC | Time |
|---|---|
| Run starts | 01:56 |
| Debug daemon is built, the app's job may start | 02:09 |
| The app's job gets a Mac | 02:33 |
| The app's job ends | 03:12 |

It is one of the two longest jobs, so the whole run should end about 7 minutes sooner on a normal night. That is an estimate: on 31 December the daemon build took 7 minutes. No test is dropped. The module tests at the end of the job still take the daemon that the run built, which is uploaded long before they start. If the daemon build got no Mac, the job builds its own, as before.
