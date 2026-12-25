The `Rust` job on `main` was red on Linux because seven tests of plugins need `bun`, and the job did not install it. These tests joined the job's list with the commands of the Rust `attnd`. The job now sets up the pinned `bun`, as the job of the Go tests does.

A run of the job with this change passes the whole list. It then stopped in the comparison of the two daemons, which another landing has since fixed.
