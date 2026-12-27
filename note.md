# The Linux test machines get our mbx 2.6.0-fork.2

landing-runner and attn-linux install version fork.2 of our own mbx. It also caches programs linked with `-no-pie`, which attnd is, so mbx no longer skips attnd itself. Nothing in the repository's builds changes.

On oma a daemon built with it and one built by plain Cargo from the same tree have the same functions and pass the same two named daemon tests. The same version runs on oma and the Mac.
