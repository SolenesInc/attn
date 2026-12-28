# Two module tests no longer fail now and then on main

A module is a folder that adds screens and programs to attn. Two tests of module programs sometimes failed on main although attn had done the right thing. Both now wait for the thing that they judge. attn itself did not change.

The first test asks that a program's changes to several saved values are all kept or none. When a save is refused, the app must hear of no change. The test had written three starting values itself a moment before, and if the app was slow to read those, the test took them for changes of the program. It now waits until the app has heard each starting value.

That test moved from Go to Rust on the way, as attn asks of a daemon test whose steps change. So the Rust tests of the daemon can now run a command of the command line, push a module, and make the home fail to save one of its values.

The second test asks that an outpost, a machine paired with your home, ends a program that does not stop when told to, together with any process that the program started. attn did end them. But a killed process takes a moment to disappear, up to 4 ms in the failures we caught, and the test looked once. It now waits for each process to end, and still fails if one never does.

We measured the second test with 100 runs on a single processor core: 5 failed before, none after. For the first we slowed the app's reading by a tenth of a second: 5 of 5 runs failed before, none of 5 after.
