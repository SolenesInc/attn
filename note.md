A test about closing terminals no longer expects something that a Mac never does. Only the test changes.

The test starts a shell that leaves a job running in the background, and checks that closing the terminal ends that job. On Linux the job keeps the terminal open, so attn ends it. A Mac takes the terminal away from the job as soon as the shell exits, so there is nothing left for attn to end. The test now runs on Linux only.
