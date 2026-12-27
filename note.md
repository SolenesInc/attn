# Keep the store of built attnds on a Mac under 20 GB

Each machine keeps the daemons that it built, so that nobody compiles the same source twice, and drops the ones unused for longest when the store is over its limit. The limit was 60 GB everywhere, measured on ai-sandbox. A Mac never reached it: the store there held 39 GB while the disk had 92 GB free.

A Mac now keeps 20 GB. Its busiest 6.8 hours made 15 GB, and 6.8 hours is the longest time after which a stored daemon was asked for again. Linux keeps 60 GB.

Checked: the line gives 20 on the Mac and 60 on Linux, and `scripts/rust-build-store_test.sh` passes. Not seen yet: the first trim of the real store on the Mac, which the next daemon build there does.
