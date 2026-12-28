# The native clippy jobs keep their build again

CI's job `Native (lint)` on Linux, the workflow `Native clippy` that a landing from a Mac waits for, and the nightly `Native` job on the Mac compiled every dependency from nothing on each run. They looked for a saved build that no job saved any more.

| | Before 27 December, 05:20 UTC | Since then | With this change |
| --- | --- | --- | --- |
| Saves of the clippy build on `main` in the two days measured | 4 on Linux, 1 on the Mac | 0 | one per change of the native manifests |
| Whole `Native clippy` run | 110 to 163 s in most runs | 210 to 285 s (3 runs) | expected as before |

**Why it stopped:** 59f214608d gave `setup-native` an input `save`, "true" by default, so that one of two test jobs does not save. The clippy jobs reach `setup-native` through a second action, `native-clippy`. When their job starts, the log shows `save-if: true`. In the step that saves at the end of the job, GitHub no longer has the value of the input, and an empty value counted as "do not save".

```mermaid
flowchart LR
  A[native.yml, tests] --> S[setup-native]
  B[native.yml, lint] --> C[native-clippy] --> S
  D[native-clippy.yml] --> C
  S -->|"at the end of the job: is save 'false'?"| K[(saved build)]
```

Now only an explicit "false" stops the save. The job that tests attn-app alone still passes "false" and still does not save.

**Checked:** the logs of 490 runs since 26 December 15:00 UTC. The last save of the clippy build is from 27 December 05:00 UTC. The job `Native (lint)` of run 52303295789 on `main` shows `save-if: true` at its start and ends the save step after a tenth of a second. The change itself can only run on `main`, because no other branch saves. I read the next run there.
