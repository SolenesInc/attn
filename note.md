One daemon test no longer fails in the Rust daemon on a busy Mac. No program changes.

The test has two apps watching one folder. The daemon sends a batch of file changes to them one after the other, and the test went on once the first app had it. The second app could then receive a report of the test's own setup writes late enough to read as its save coming back. The test now waits for one more batch, which the daemon sends only after the first has reached both apps.

On one Mac with all ten cores kept busy, the Rust daemon failed 5 of 450 runs before and 0 of 450 after. The Go daemon passed 90 of 90.
