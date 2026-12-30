Testing a release on your own Mac (`release.sh --mac local`) now builds everything on that Mac.

Before, the build helper `kiln` could build the app's tests on a Linux machine and start them on the Mac without the settings the repository gives them. One of those is a bigger stack, so the app's test suite stopped at its first test and the release could not pass. Whether that happened depended on which machine had built last, so it came and went.

GitHub's Macs never use `kiln`, so the two places now test the same way. The first run on a Mac takes longer, because it compiles by itself.
