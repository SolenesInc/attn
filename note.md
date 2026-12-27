A nightly or release run now starts its Mac jobs again when GitHub had no Mac for them.

Until now a job that waited 15 to 28 minutes without a Mac was cancelled, and the run stayed red although no test had failed. That happened in each of the last six nights, to 18 of 34 jobs, so `main` had no full Mac result since 20 December. Somebody had to start those jobs by hand.

```mermaid
flowchart TD
  A[Nightly or release run of CI macOS ends red] --> B{Did a Mac job run and not pass?}
  B -- yes --> R[The run stays red]
  B -- no --> C{Did jobs get no Mac, and is the run younger than six hours?}
  C -- no --> R
  C -- yes --> D[Start those jobs again] --> E[The run ends]
  E -- red --> B
  E -- green --> G[Full Mac result]
```

Jobs that passed keep their result. Jobs that were skipped because the shared daemon build got no Mac run after it. A test that failed never runs again this way. When one job failed and another got no Mac, the run stays red as it is, and the lost job waits for the next night.

The cost is time: a night can now take up to six hours, plus the last attempt, until its result is final. An attempt ends only with its longest job. In the last six nights that took 16 to 140 minutes, so six hours hold only a few attempts on a slow night. Runs that someone starts by hand, and pull requests, are not restarted.

Checked against the logs of four real nights, without starting anything: it would restart exactly the four lost jobs of 27 December, and leave a night with a failed test alone. The first real restart comes with the next nightly run that loses a job.
