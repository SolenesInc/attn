Landing from a Mac works again when the change needs the script tests or the app's whole test suite.

Since yesterday such a landing stopped before its tests with `awk: newline in string`. The script that picks the landing tests gave `awk` the list of Rust test suites as one value with line breaks in it. Linux's `awk` takes that, and the one that comes with macOS refuses it. The list now reaches `awk` through its environment, which both accept.
