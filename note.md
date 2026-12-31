# A panic the app survives no longer takes later work down with it

When something in the native app panics, the app writes a crash log and often keeps running. Until now that recovery was fragile. If the panic happened while a thread held a lock, Rust's standard lock marked itself "poisoned", and every later use of that lock panicked as well. One bad browser event could break every later browser action in the window.

The app and its connection to the daemon now use `parking_lot`, a lock library with no poisoning. The panicking thread releases the lock as it unwinds, and the next user takes it as normal.

```mermaid
flowchart LR
    P["A thread panics while holding a lock"] --> L["Crash log written, app keeps running"]
    L --> O["Before: the lock is poisoned, so each later use panics"]
    L --> N["Now: the lock is released, so later uses go on"]
```

The trade-off: data that was half changed when the panic hit stays as it was left, and later code reads it.

The lint that forbids `.unwrap()` in the native app had one exception, for these locks. That exception is gone, so any new `.unwrap()` in shipped native code now fails the check.

`parking_lot` was already part of the app through its Luau engine, so this adds no new library to the build.
