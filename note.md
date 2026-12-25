# Let one release build of attnd run on a machine at a time

A release compile of the Rust daemon takes 9 to 13 GB of memory. On 2026-12-25 several agents ran one at the same time and ai-sandbox ran out of memory, with no build moving. The build store, which every test script and app build asks for the daemon, now lets one release compile of it run on a machine. A second one says that it waits and names the debug build, which never waits. When the first one built the same source, the second takes its binary and compiles nothing.

A `cargo build --release` run by hand does not go through the store, so it takes no lock.
