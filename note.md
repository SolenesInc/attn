# A module test no longer takes one process for another

Only a test changes. It checks that the app's start of a module leaves a running program as it is, so it has to know which process ran before.

Since `18c92c6216` a new module's program starts by itself. The test made its module in two versions, so the program started twice, and the test took the first process number that it heard. When the first process was slow to report, that was the wrong one. The module now has both of its programs in the first version, and each starts once.
