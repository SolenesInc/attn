CI on Linux now compiles the daemon that its tests drive once per run instead of in every job.

A run used to compile the debug daemon in six jobs, and until earlier today App acceptance compiled a release daemon as well. A job of its own, Daemon build, now compiles the debug one, strips it, and hands it to every Linux job that drives a daemon. The release daemons for x86 and ARM still come from Release Preflight, which is the only proof that the release build works.

```mermaid
flowchart LR
  C[Changes] --> B[Daemon build<br/>one debug daemon]
  B --> D[Daemon 1 to 4]
  B --> P[PTY upgrade]
  B --> A[App acceptance]
  B --> R[Rust daemon<br/>SDK corpus and drivers]
  C --> K[Rust crates<br/>clippy and cargo test]
  C --> F[Release Preflight<br/>release daemons and<br/>both glibc checks]
```

**How a job gets the daemon.** The build store names each program by a hash of everything that goes into it. The uploaded file carries that name, so a job only takes a daemon built from exactly its own sources, and places it where the build scripts already look. If the run has none with that name, the job compiles its own and says so in a notice on the run's page. That is expected on macOS, in workflows started by hand, and for a pull request that is behind `main`.

**What moved.** The two Rust steps that need a daemon left the crates job, so clippy and `cargo test` do not wait for the build. The check that the daemon runs on machines with the old glibc 2.28 left its own job, which spent about 17 minutes building the same program as the x86 preflight. It now runs in the preflight. When the preflight is carried over from an earlier run with the same inputs, so is this check.

**When the build fails,** the jobs that need it are skipped and Acceptance is red. It is skipped only when every group that needs a daemon is carried over.

These are job times on GitHub's runners, from one run on `main` and one test run of this branch with the same product code. The test run's dependency cache for Daemon build was empty.

| Job | Before | After |
| --- | ---: | ---: |
| App acceptance, build | 1,618 s | 409 s |
| Rust crates | 1,721 s | 1,212 s |
| PTY upgrade | 837 s | 321 s |
| Old glibc build | 1,074 s | gone |
| Daemon build | none | 597 s |
| Rust daemon, drivers | none | 392 s |

Part of App acceptance's gain comes from d62d153680, which switched it to the debug daemon. Both runs recorded the same 20,057 tests.
