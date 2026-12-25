# The Rust daemon's test job on CI starts again

Round 9 made scripts/rust-target-tests.sh build the module checker. On CI the build store refused to keep that build, because a build script of Rune reads the variable CI, and the job ended before its first test. The checker is now built without CI in its environment.
