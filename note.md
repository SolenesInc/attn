A daemon that starts while another is taking over no longer waits on a lock the live daemon keeps.

A daemon takes the PID lock and then writes its PID. A second daemon looking in between read the previous, dead PID and waited for the lock to come free. In production that cost up to 5 s; in stack tests, whose clock is stepped, it blocked every reverse bridge to the home for 60 s and turned main red in `TestAnAppWhoseHomeIsUnreachableIsToldWhyAndConnectsWhenItReturns`. The waiting daemon now re-reads the PID file and reports "already running" once it names a live process.

That relay test also starts the home before `retry_home`, because the retry itself starts a home daemon when none runs.
