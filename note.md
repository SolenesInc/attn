**The scan for a red main no longer counts a run that someone cancelled by hand.** Its verdict job fails only because the other jobs were cancelled, yet the scan named it red and started a Sheriff every half hour. A job that failed before the cancel still counts.

The sheriff skill now describes the macOS list as it runs since dccbb7a1ab: every night, on dispatch and for a release commit.

Checked: the new test fails with the old script and passes with the new one. On the real runs, the scan no longer names 52008339264, the run cancelled on 26 December. It now names 51931779716, the nightly in which two Mac jobs got no runner, which issue 938 records.
