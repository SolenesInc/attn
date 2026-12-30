A test that sends a daemon to its death no longer fails because the daemon died too soon.

Some tests of the daemon check that attn recovers when it is killed halfway through a task, five times in a row. Each new daemon picks the task up by itself and dies at the same step again. The test kit insisted that each daemon first said "ready". On a slow Mac the daemon reached the step before it said so, and the test failed with `the daemon's start: None`, although attn did all it should.

The kit has one call for this now, `World::start_into_crash(point)`. It starts the daemon and waits until it has died at that step, ready or not. A daemon that ends in any other way still fails the test. `restart_crashing_at` still waits for "ready", for tests that talk to the daemon before it dies.
