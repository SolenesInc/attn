The nightly Mac run no longer builds attn's Mac app a second time. The job that did it, "Native release preflight", was the longest of the run: 49 minutes on 29 December, and about 35 once it can start from the build of the night before.

It compiled the app with the settings of a release, looked at its files and its signature, and threw it away. Nothing ever opened that app. In the 33 nightly runs that had the job, it never failed. It is also gone from pull requests.

```mermaid
flowchart LR
  N["Nightly Mac run"] --> A["App acceptance:<br/>builds the app, installs it, opens it, uses it"]
  N --> U["PTY upgrade:<br/>updates from the last release, terminals survive"]
  N --> T["Tests of the daemon, the native app and the command line"]
  N -.->|removed| P["Native release preflight:<br/>builds the app again, checks its files"]
  R["A release"] --> S["Builds the signed app,<br/>checks its files and signature"]
```

The price: a change that breaks only the release settings now shows when somebody starts a release. The release runs the same check on the signed app and stops before anything is public.
