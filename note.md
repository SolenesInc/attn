38 more Wire tests now run against the daemon as a separate program instead of inside the test process. Two daemon timings became steppable to allow it: the tile-document poll runs on the daemon's clock, and the clock holds until plugins are discovered at start. Production keeps its 750 ms poll, checked with an edited file on an outpost reaching the home's tile without a step clock.

Also fixes a test that failed 10 of 40 runs on main, TestFollowedFilesRefusesARegularFileReplacingAFollowedFolder: it deleted a followed folder file by file, and the view was sometimes read half-deleted.
