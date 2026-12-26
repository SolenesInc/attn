# The Rust jobs on the Mac get the time that they take

- `main` went red because the Daemons job was stopped at its limit of 120 minutes. No test had failed.
- The Go tests alone take 88 to 100 minutes on GitHub's Mac now, and the Crates job took 115 in the same run.
- Both jobs may take 240 minutes. Every check stays.
