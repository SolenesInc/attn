# A new commit no longer compiles the app again

A source install compiled attn's app again whenever only the commit or the build time was new, because both were compiled in. The daemon already avoids this: a tool writes them into the finished program. The app now gets them the same way.

```mermaid
flowchart LR
  subgraph before
    A[commit, build time, instance] --> B[compile the app] --> C[sign]
  end
  subgraph now
    D[compile the app only when its source changed] --> E[write commit, build time, instance into it] --> F[sign]
  end
```

| `make install` for a named instance (user's Mac) | crates compiled |
|---|---|
| first install | 562 |
| after a new commit without a source change | 0, 20 s in all |
| the same source for another instance name | 0 |

Before, an app without a change took 81 to 95 s with the release profile, and about 20 s with the source profile of `e2aeec26b3`.

**What moved.** Version, commit, build time, source fingerprint, instance name, port and bundle id. None of them chose what is compiled. The list of uncommitted files can be longer than the space in the program, so a diagnostic report now reads it from `build-identity.json`, which every installed app carries.

**Checked.** Settings → Updates, the app's own build state and a saved diagnostic report show the new commit and time, also with an uncommitted file. A source build and a public release build, both signed ad hoc as CI does, pass `scripts/check-macos-release-app.sh`. An app that nobody stamped refuses to start and says so, as before.

The place in the program that the tool fills now lives in the small crate `rust/attn-stamp`, for the daemon and the app. `scripts/stamp-attnd` is now `scripts/stamp-build`.

**Also here.** Two script tests that failed on a Mac since tonight and stopped every landing from one: `in-gate-clone_test.sh` compared file times in whole seconds, and `linux-bundle_test.sh` used an option that the `chmod` of macOS does not have.

The Go tests also stopped compiling on a Mac when the Go daemon was deleted, because its Mac files stayed without the code they use. They are gone now.
