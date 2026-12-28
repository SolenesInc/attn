A landing that changes the app no longer compiles again what other people landed on the app before it, when the background build of `main` has finished on that machine.

After each landing, a Linux machine builds the new `main` in the background, in the folders where the next landing's checks compile. Until now it did this only for the daemon. The app's two folders, one for its tests and one for its lints, stayed as the last app landing left them. A landing 13.5 hours later then had to compile everything in between. Now the background build fills those two folders too.

```mermaid
flowchart LR
  push[A landing is pushed] --> build[Background build of main]
  build --> d[Daemon: build and lints]
  build --> a[App: tests and lints]
  d --> next[The next landing compiles only its own change]
  a --> next
```

One real app landing (dde09900cb), checked twice on ai-sandbox at a load of 39 to 49. "Before" starts from the old folder, "after" from a folder where the background build had finished:

| Step | Before | After |
|---|---|---|
| Compile the app's tests | 230 s, 8 crates | 129 s, 5 crates |
| Lints (`make check-native`) | 141 s, 9 crates | 84 s, 6 crates |

The crates that are left are the three that the landing changed and those that depend on them. When `main` has no change for the app, the two new steps compiled nothing and took 43 to 54 s at the lowest priority, mostly in checks that do not compile. A landing that needs a folder while the background build uses it stops that build and takes the folder over, as it already did for the daemon.
