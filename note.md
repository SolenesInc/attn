# A nightly now makes itself after each night's review

When the nightly review of `main` ends, it moves the branch `reviewed`. That now
starts the workflow `Release nightly`, which builds the newest reviewed commit
that passed CI, tests the app on a Mac, and publishes it as a GitHub prerelease.
Installs that follow nightlies are offered it. Everybody else notices nothing.

```mermaid
flowchart LR
  A[05:00, the review of main starts] --> B[The review moves the branch reviewed]
  B --> C{New commit that passed CI, and no nightly yet today?}
  C -- no --> D[Nothing happens]
  C -- yes --> E[Build, test, notarize]
  E -- passed --> F[Publish the nightly, delete those older than 30 days]
  E -- failed --> G[Publish nothing, open an issue]
```

**Why 05:00 in Stockholm:** GitHub's free Macs are scarce, and the nightly needs
one. This is how often our Mac jobs got a machine within 15 minutes from 9 to 30
December:

| Time in Stockholm | Got a Mac within 15 minutes | Jobs |
|---|---|---|
| 01:00 to 03:00 | 48% | 62 |
| 03:00 to 05:00 | 62% | 61 |
| 05:00 to 09:00 | 73% | 77 |
| 09:00 to 16:00 | 53% | 146 |
| 16:00 to 20:00 | 42% | 131 |
| 20:00 to 01:00 | 54% | 126 |

**The Mac also does less while everything waits for it.** It now fetches Chromium
and makes the generated files while Linux still compiles the programs. And it packs the
update's archive while Apple checks the disk image, which speeds up normal
releases too.
