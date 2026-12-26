One daemon test no longer fails on a Mac for the reasons it did. No program changes.

The test saves a watched file through attn and checks that the save is not reported back as somebody else's edit. A Mac reports file writes made just before a watch began, so the daemon reports the test's own setup writes a moment after the watch opens. That is correct of the daemon, but the test read the report as the save coming back. It also waited for a later edit of a second file without marking where to start, so the same early report ended the wait at once and the test ran ahead of the daemon.

The test now waits for a fresh file to be reported before it saves, and waits only for reports that come after its edit.

Measured on one Mac, 90 runs each with all ten cores kept busy: the Go daemon failed 8 times before and 0 after. The Rust daemon still failed 2 of 90 on the first of the two reports, and passed 180 of 180 with event logging on; that remainder is not explained.
