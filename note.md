The Linux job that builds the Rust daemon for old glibc no longer fails on `main` when it starts with an empty build cache.

After building, that job deletes this repository's own crates from `rust/target` so they stay out of GitHub's Rust cache. The release build now goes to a folder that the worktrees of a machine share, so on a cold cache `rust/target` does not exist, and `find` on a missing folder fails the job. The step now does nothing when the folder is absent.

Not changed: the job's release build is outside `rust/target`, so it is not cached and is built from scratch.
