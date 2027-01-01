Two tests that made `main` red at 0038180990 are repaired. Nothing changes in the product.

**The order of a module's commands.** Since 0038180990 attn offers a module's commands in the order that its `module.toml` declares them. One test of the daemon still expected them by name. It now expects the declared order.

**The processes of another machine.** A test starts a program in a shell on an outpost and checks that `attn machine ps outpost --filter 31339` lists it under its session. The shell printed "started" and only then became `sleep 31339`. While a process replaces its program, Linux reads its arguments as empty for a moment. attn then knows it only by its bare name, so the filter finds nothing. On the CI machine the listing fell into that moment.

The race is as old as the test. To confirm it, a process that replaced itself without pause was listed 100 times through the same commands, and 14 listings missed it. The test now starts a process that prints "started" itself and then only waits for input, so its arguments are already in place. 100 listings of that process missed it in none.
