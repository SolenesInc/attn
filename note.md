# The view test that turned `main` red runs in process again

`TestAViewRunsItsCommandOnlyOnceTheUserStartsIt...` closes the only app window and expects the view's command to stop. Against a daemon in its own process, the test cannot tell when the daemon has noticed the close, so the command could run once more (CI run 51046364121).

The product is fine: the command stops as soon as the daemon sees the close. The test goes back to starting the daemon inside the test process, where the close is seen at once. The ten other tests that close an app and run against a program do not depend on that moment.

This makes 89 Wire tests that still run in process. The landing before it said 1,705 run as programs; the count is now 1,703, and one test starts no daemon.
