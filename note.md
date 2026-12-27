# A landing builds main's daemon once and leaves no process behind

`490c7ac330` started a process on each landing machine that stayed for hours and looked at `main` every 20 s. That is a service on shared machines that nobody had agreed to, so it is gone, and the one it had started on oma is stopped.

Now a gate that passed starts `scripts/build-main-attnd`. It waits until `land` ends, which is after the push, builds the debug `attnd` of the newest `main` once at idle priority, and ends. The next landing on that machine without a change to the daemon finds it ready. It builds nothing when less than 20 GB of memory are free, the room for two such builds.

What it does not cover: a `main` that another machine moved since the last landing here. The next gate builds that daemon itself, as before.
