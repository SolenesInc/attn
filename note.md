The tests that run a Pi chat no longer need Node.js in `/usr/bin`.

The stand-in Pi of the Rust daemon tests runs attn's real Pi extension, which is JavaScript, in Node.js. Each test gives its daemon a small, fixed `PATH`: the test's own `bin` folder, `/usr/bin` and `/bin`. GitHub's Linux machines have Node.js in `/usr/local/bin`, so the stand-in died there with `exec: "node": executable file not found in $PATH`, and the first Pi test failed on `main`.

A test with a Pi now links the machine's own Node.js into its `bin` folder. The `PATH` stays fixed, so nothing else on the machine leaks into a test. Nothing changes in the product.
