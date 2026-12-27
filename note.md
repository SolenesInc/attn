A landing gate that is stopped now stops its background checks too.

Since c8eb7f1b5e, Ctrl-C or SIGTERM left `check-native`, `check-rust` and `check-go` running with their locks, so the next gates on the machine waited for them (bug 9ae0c2e). Each check now has its own process group, and the gate stops the ones it started.

A new test stops a gate while each of the three checks runs, and sees the check end and no file left behind. It fails without the fix.
