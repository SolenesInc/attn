# Tell every check of the gate to stop before waiting for one

A stopped gate could wait for good, and with it any landing that changes Rust, because `scripts/land_test.sh` stops a gate on purpose. One landing hung on it for 100 minutes.

**Cause.** The gate told the landing tests to stop, waited for them, and only then told the other checks. Bash can lose a job that ends just as a signal comes. Its wait then lasts until any other job ends, and those were never told to stop.

| order on a stop, outside attn, bash 5.3.9, 4 CPUs | hung |
|---|---|
| tell one, wait, tell the next | 164 of 400 |
| tell all, then wait | 0 of 8,000 |

**Checked.** `scripts/land_test.sh` now holds the landing tests' job until the other check has ended. It fails with the old order in both runs, and passes 6 of 6 side by side on 4 CPUs with the new one.
