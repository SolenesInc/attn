The tests of the Rust code that starts terminal hosts now also run on a machine that has never built such a host. They build one first, and that failed on GitHub's Mac.

The tests run under cargo, Rust's build tool. It tells every test the version number of the code under test. The store that keeps finished host programs saw those numbers, took them for something the host depends on, and refused to keep it. On a machine that already had a host in the store, nothing was built, so nothing failed. The tests now hide these numbers from the build.

Only tests change.
