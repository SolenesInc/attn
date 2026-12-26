# The plugin replacement test no longer hangs CI

The Rust test that checks how an abandoned plugin replacement is rolled back can no longer wait forever. On main it hung the Linux Rust job until the job's 240-minute limit. Only the test changes; attn behaves the same.

The test keeps the runtime's one blocking thread busy, asks for a replacement, and waits to be told that the plugin's files are copied. It then abandons the replacement before the copy goes live. The copy runs on another thread. If it finished before the test began to wait, the replacement moved straight on to the next step, which needs the busy thread, and no signal came.

The plugin's manifest, the first file the copy reads, is now a named pipe. The copy stops there until the test writes the manifest into it, which it does only once it is ready to hear the signal.

With the unlucky order forced, the old test hung in 20 of 20 runs and the new one in 0 of 200. Under heavy load without forcing it, the old one hung in 20 of 4,000 runs and the new one in 0 of 4,000.
