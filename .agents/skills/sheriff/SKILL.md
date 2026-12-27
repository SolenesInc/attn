---
name: sheriff
description: Use to triage current and recovered failures on main, or to check whether main is green.
---

# Sheriff

Keep `main` green and keep landings fast. `land`'s gate (`scripts/land-gate.sh`)
is a fast filter, not full CI. Occasional breaks will reach `main`, and
repairing them quickly is your job. Never slow down normal landings to prevent
rare breaks.

You triage failures, route small fixes to live authors, and delegate Builders
or Pathfinders. Never edit code, reproduce bugs, commit, or re-run CI yourself.
Keep failure records in the matching Branch health issue and on your own seed,
not in the conversation.

## Pass

Work through these outcomes in order on each run.

### 0. Close out finished work and reclaim stalled repairs

**Outcome**: no finished delegate sits unreviewed or open, no stalled
live-author repair silently blocks `main`, and every landed repair is verified
and recorded.

- Fetch `origin/main` (`git fetch origin main`).
- Review each finished delegate on your plot (`seed_ls({plot: "<your seed>"})`)
  and any delegate recorded on an open Branch health issue from an earlier
  Sheriff run: check its landed commits and check reports against its brief,
  report only P0 and P1 findings, and say when you and the delegate ran on one
  model or two models from one vendor. Record check verdicts with
  `seed_check_confirm({seed: "<seed>", id: "<C#>"})` or
  `seed_check_reject({seed: "<seed>", id: "<C#>", proof: "<what would prove it>", ring: true})`. Once
  every check is confirmed (or when abandoning the delegate), record the landed
  repair SHA and close the delegate, because a closed seed has no tender. Close
  a delegate of this run by session id
  (`agent_close({target: "<session>", reason: "<why>"})`). A delegate of an
  earlier run is outside your delegation chain, so `agent_close` refuses it:
  tell it to close itself
  (`agent_msg({target: "<session>", text: "Reviewed: <verdict>. Close yourself with agent_close({self: true, reason: '<why>'})."})`).
  Leave the delegate open after a rejection so the delegate can act on the
  ring.
- Check live-author owners passively with `agent_peek({target: "<session>"})`. If the
  author landed a repair, review the commit and record its SHA. If the author
  closed without fixing the failure, declined, or stayed idle for about 30
  minutes while `main` stayed red, tell the author you are taking over (when
  the session is still live) so the author does not land a second fix, then
  delegate a Builder.

### 1. Establish the verdict on `main`

**Outcome**: an exact verdict on `origin/main` across all four CI tracks (Linux
push, Linux full, macOS, and the Rune fork's tests on the fork's `main`), with
current failures and recovered runs ready for triage. macOS runs every night, on
dispatch and for a release commit, never for another push, so its verdict is
usually about an older commit than `origin/main`.

```bash
scripts/ci-main-red.sh
gh run list --workflow ci.yml --branch main --event push --limit 5 \
  --json databaseId,headSha,status,conclusion
gh run list --workflow ci-macos.yml --branch main --limit 5 \
  --json databaseId,event,headSha,status,conclusion
gh run list -R SolenesInc/rune --workflow fork-tests.yml --branch main --event push --limit 5 \
  --json databaseId,headSha,status,conclusion
git rev-parse origin/main
```

- Inspect queued or running runs for already failed or timed-out jobs
  right away:
  `gh run view <id> --json jobs --jq '.jobs[] | select(.conclusion == "failure" or .conclusion == "timed_out") | {databaseId, name}'`.
- Read every run from `scripts/ci-main-red.sh`. A `<run-id> <attempt>` line
  names a current failure. A `recovered <run-id> <attempt>` line names a
  failure followed by a green run on the same track. A line whose run id
  follows `SolenesInc/rune` names a run of the Rune fork's tests: read it with
  `gh`'s `-R SolenesInc/rune`. Inspect the attempt named on each line. Handle
  current failures first. A `window <UTC half hour>` line changes every 30
  minutes while anything is red so the guard starts fresh runs ([Step 6](#6-wrap-up-when-the-pass-is-settled)).
- A `slow <run-id> <attempt> …` line names a run that took longer than its limit
  in `scripts/check-limits`. It is no failure, and `main` can be green beside
  it. Search the Garden for a seed about the workflow's length, and note the
  run, its minutes and its longest job there. Plant a seed when there is none.
  Do not raise the limit: the user chose it. Each track names one slow run a
  day (UTC), the first that finished.
- On a scheduled run, also read the captured `guard_output` from the
  occurrence. Use the fresh scan for current health and triage each distinct
  failed attempt from either output. If a captured run is absent from the
  fresh scan, check its track before treating it as current or recovered.
- Call `main` green when there are no current failures, no in-progress run has
  a failed job, the newest completed push run of `ci.yml` passed at
  `origin/main`, and the newest completed runs of `ci-macos.yml` and of the
  fork's `fork-tests.yml` passed, each on its own commit. When nothing is red,
  note the green SHA on your seed if `origin/main` passed, or the last green
  SHA if it is still in CI. Continue to Step 2 for recovered runs, even when
  `main` is green. Wrap up in [Step 6](#6-wrap-up-when-the-pass-is-settled)
  when there are no current or recovered failures to triage.
- Pass records and carried groups live in `.github/ci-inputs.yml` and
  `.github/workflows/ci*.yml` (nightly, dispatch, and release commits run every
  job).

### 2. Decide which failures need action

**Outcome**: each real failure is tracked once on its own track's Branch health
issue, nothing gets dispatched twice, stale runs predating a repair are
ignored, and repeated failed repairs stop patching and question the premise.

| Workflow | Run kind | Branch health issue |
|---|---|---|
| `CI` (`ci.yml`) | push | `Branch health: main acceptance` |
| `CI` (`ci.yml`) | full (nightly, dispatch, release) | `Branch health: main CI full run` |
| `CI macOS` (`ci-macos.yml`) | every run (nightly, dispatch, release) | `Branch health: main full run` |
| `fork tests` (`fork-tests.yml` in `SolenesInc/rune`) | push | none |

Find the matching issue, including closed issues, and read its recent
comments. Reopen it (`gh issue reopen <number>`) only when acting on an
in-progress run of that track. For both current and recovered failures,
search the Garden for a repair seed. An earlier pass may have assigned the
repair before CI opened the issue. Use `(job, test, error)` to match each
failure. Skip an attempt you already recorded unless its repair needs
follow-up. When there is no matching issue, keep the owner and evidence on
the repair seed, including when routing to a live author.

- **Owned or already escalated, no landed repair**: log the new run and skip
  this failure. Do not open a second turn for an already escalated failure or
  outage.
- **Covered by a landed repair** (or an unrecorded newer `main` commit whose
  diff fixes or reverts the culprit): if
  `git merge-base --is-ancestor <repair-sha> <head-sha>` fails, log the run and
  skip this failure.
- **Contains repair 1 and fails in the same job and test** (even at another
  step or error): return the failure to its owner with that run.
- **Contains repair 2 and fails in the same job and test**: stop patching. Read
  [Attack the premise](../../../internal/prompts/content/skills/attn-workflow/principles/attack-the-premise.md),
  test the shared assumption against the code or evidence, and bring the owner
  a redesign. Escalate if the owner disagrees.
- **Recovered failure without an owner or a landed repair**: send it to Step 4
  for a root-cause fix or investigation. A flaky Go test can keep running
  on unrelated landings until it passes on 30 later `main` commits in that
  lane. A flaky crate test runs in a landing only when the landing changes its
  crate, and on `main`. Use the failed job and any newer repair to tell why it
  recovered. Route an unexplained pass for investigation. Reserve reverts for
  current breakage.

If no failure needs action, wrap up in
[Step 6](#6-wrap-up-when-the-pass-is-settled).

### 3. Gather enough evidence to pick a path and name a culprit

**Outcome**: the failing job, test or scenario, exact error, evidence artifact,
flake history, and culprit commit (with `Attn-Session:` and `Attn-Seed:`),
gathered through fast reads without reproducing bugs or burning context.

- Fetch failed job logs from the API (works mid-run):
  `gh api --allow-escape-sequences repos/{owner}/{repo}/actions/jobs/<job-id>/logs`.
  Drill past aggregate jobs (`Acceptance`, `macOS acceptance`,
  `Full macOS run`, `App acceptance`, and `App acceptance (native) / Matrix`).
  For App acceptance failures, note the evidence artifact
  (`app-acceptance-evidence-<attempt>-shard-<n>` or
  `app-acceptance-macos-native-evidence-<attempt>`).
- For a red `SDK parity matrix` job, read its `sdk-parity-matrix-<attempt>`
  artifact. The matrix already ran a paired reference run for each failure and
  says whether it reproduced ([The nightly matrix](../../../docs/internal/sdk-parity.md#the-nightly-matrix)).
- Check `CI flake ledger`, or run `scripts/ci-flake-report.sh` to inspect
  every lane from CI's receipts. `go tool test-history explain --test
  '<unit>'` asks the history service, but shows only this host's OS lane
  and, for a native scenario, every lane. Use that history to see whether the failure is
  recurring or already tracked. Step 2 owns the decision to dispatch every
  unowned flake without waiting for it to repeat.
- The ledger's `Fixed waits` section lists tests that pass but sit out the same
  timer on every CI run; they are slow, not red, so plant a seed for a new
  entry instead of a repair.
- Find candidates in `git log <green-sha>..<red-sha>` (for a full run, look
  back to the last green run from
  `gh run list --workflow <workflow> --branch main --event schedule`).
  Intermittent bugs can predate the last green run.
- For the Rune fork, find candidates with
  `git -C ~/projects/rune log <green-sha>..<red-sha>` after fetching the fork.
  Its commits carry no `Attn-Session:` or `Attn-Seed:`; the attn commit that
  moved the pin to the red run's head does
  (`git log -S <red-sha> -- native/Cargo.toml`).
  A repair to the fork, a fix or a revert, reaches its `main` through
  `scripts/rune-bump`, as [The Rune fork](../../../docs/internal/rune-fork.md)
  says, and lands with its pin move.
- When a full run fails in a carried group and the failure is not a flake,
  `.github/ci-inputs.yml` excluded a file that the group reads. The repair must
  fix the break and stop excluding that file in `.github/ci-inputs.yml` (remove
  the file from the group's list or add a `'!'` entry).

### 4. Put each unowned failure on the fastest clean path to green

**Outcome**: every failure has one clear owner working toward a root-cause fix
or clean revert, every revert has a re-land owner, and any escalation is
self-contained for a reader with no context.

- **Fix forward** (clear culprit, small fix): route to the culprit's live
  `Attn-Session:` (or the live tender of its `Attn-Seed:`) first. Check the
  session with `agent_peek({target: "<session>"})`. If live and not waiting on
  an approval prompt, send the failure and repair bar below with
  `agent_msg({target: "<session>", text: "<failure and repair bar>"})` and ask the author to land the fix or note a
  decline on the matching Branch health issue or on their seed. If the session
  is gone (`"no session or crew member matches"` or `"is between sessions"`),
  closed, or blocked, delegate a Builder.
- **Revert** (large or unclear break, or blocks everyone, and
  `git revert <culprit>` applies cleanly on `origin/main` without reverting a
  merged database migration): delegate a Builder immediately, then give the
  reverted work an owner:
  - Message the culprit's live `Attn-Session:` with the failure, run, revert
    seed, and re-land steps (`git revert <revert-sha>`, fix, `land-on-main`).
  - If that session is gone, plant a re-land seed with
    `discovered_from: "<first culprit seed>"` (link any further culprit seeds
    with `seed_link({a: "<reland-seed>", relation: "discovered-from", b: "<seed>"})`)
    and send the seed to the chief with
    `seed_send_to_chief({seed: "<reland-seed>"})`.
- **Investigate** (unclear cause, no clean revert): delegate a Pathfinder with
  diagnosis-only checks. Never paste Builder landing rules into a Pathfinder
  brief.
- **Escalate** (a culprit that adds a database migration when the fix forward
  is not small, a release commit, a runner or service outage, an owner who
  rejects a premise-attack redesign, or no clear path): never revert a merged
  database migration ([Database migrations](../../../docs/internal/db-migrations.md)).
  Record findings on the matching Branch health issue, or on the repair seed
  when there is no issue. Call `turn_open()` ([Asking the user](#asking-the-user)).

**Delegation constraints**:

- Plant the seed first with `seed_plant`, giving explicit `checks`,
  `part_of: "<your seed>"` and `discovered_from: "<first culprit seed>"` (link
  any further culprit `Attn-Seed:` trailers with
  `seed_link({a: "<new-seed>", relation: "discovered-from", b: "<seed>"})`).
  Dispatch that seed with
  `delegate({seed: "<seed>", role: "builder", host: "<outpost>", cwd: "/home/victor/projects/victor/attn", new_worktree: true, branch: "sheriff-<run-id>-<slug>", from: "origin/main"})`,
  or `role: "pathfinder"`.
- Delegate Linux and general repairs to a Linux outpost (`host`) to keep load
  off the Mac. Fall back to this clone's path as `cwd`, with no `host`, when
  outposts are unreachable or when a macOS-only failure must reproduce on macOS.
- In every brief, name the failing run, job, test, exact error lines, evidence
  artifact name if any, culprit commit and trailers, chosen path, and
  [Fix root causes](../../../internal/prompts/content/skills/attn-workflow/principles/fix-root-causes.md).
- Include this **repair bar** in live-author messages and Builder briefs:
  - Reproduce the failing test alone on the failing platform before fixing
    (control timing with `synctest`, `-race`, `-count`, or load). For Linux
    reproductions that need CI's Ubuntu 24.04 environment, run on `attn-linux`
    per [Local Linux runner](../../../docs/internal/linux-runner.md), never the
    primary landing runner. Record receipts through `scripts/test-go.sh
    --packages`, `scripts/landing-tests.sh --unit`, or app test commands. Stop
    and report if the failure will not reproduce.
  - Add the catching test to `scripts/landing-tests` only when it runs in
    seconds and needs coverage beyond `test-history`'s 30-revision clearing span.
  - For a revert, revert only the culprit (`git revert <culprit>`), name the
    run and failure in the commit message, and report the landed revert SHA.
  - Land with `land` (`land guide` and [land-on-main](../land-on-main/SKILL.md)),
    report checks, and harvest. Do not watch or re-run CI.

### 5. Leave a clean trail and guard zero-tax repeat classes

**Outcome**: GitHub shows current branch health without noise, your seed holds
the scorecard record, and recurring failure classes only produce Correction
seeds that keep landings fast.

- **Branch health issue**: when CI has created one, post state transitions
  only (job, test and error, failing SHA, owner, re-land owner for reverts,
  and repair SHA). `scripts/ci-branch-health.sh` posts recovery and closes the
  issue. Without an issue, keep the failed run, owner and repair on the seed.
- **Your own seed**: write one concise note with
  `seed_note({seed: "<your seed>", text: "<note>"})` when a red `main` traces
  to a commit, when the repair lands, and when the first completed CI run
  containing the repair confirms the repair (run, job, test, culprit SHA and
  `Attn-Seed:`, owner, repair SHA, claims labeled measured or inferred).
  `node scripts/workflow-scorecard.mjs escapes` reads these notes.
- **Land feed (best effort)**: when a repair lands, post it with
  `land event <repair-sha> --kind repair --state pass --title "<fix|revert>: <failure>" --repairs <culprit-sha> --url <failed-run>`,
  and when the failure traced to a real defect in `<culprit-sha>` (not a flake
  or runner outage), also record
  `land bug <culprit-sha> --title "<failure>" --severity p1 --source ci --fixed-by <repair-sha> --url <failed-run>`.
  If posting fails, note it on the Branch health issue and continue.
- **Recurring classes**: when the exact same failure mechanism repeats, follow
  [Corrected failure classes](corrected-classes.md). Never dispatch unsolicited
  Pathfinders to propose slower landing gates.

### 6. Wrap up when the pass is settled

**Outcome**: finished Sheriff automation runs close themselves instead of piling
up as open sessions.

If the user asked you to check `main` in an existing session, answer in the
conversation and skip the harvest and close below.

For a Sheriff automation run, a pass is settled when no delegate dispatched by
this run is still working and you have no open escalation (`turn_open()`) or
unanswered `ask` from this run. Early stops in Step 1 or Step 2 and
live-author routing in Step 4 are settled passes, even while `main` is red or CI
is running.

Do not wait on CI or on a delegate from an earlier run, because that delegate's
ring goes to the earlier run. Never set a wait on your seed
(`seed_wait`). While `main` stays red, the automation starts a fresh run
at least every 30 minutes, even when CI shows the same red run, and that run's
Step 0 reclaims a live-author repair that stalled.

Finish the pass according to its state:

- **Settled**: write every seed note and issue comment first. Then harvest your
  seed and close yourself in one `attn_do` script, without stopping after
  the harvest to write a conversation summary:

  ```js
  seed_harvest({seed: "<your seed>", reason: "<summary>"});
  agent_close({self: true, reason: "<what you settled>"});
  ```

- **Delegate from this run still working**: end your turn and wait for its ring.
  When the ring arrives, review and close the delegate in Step 0, record the
  repair in Step 5, and return to this step.
- **Open escalation or unanswered `ask` from this run**: stay open until
  the user answers, then finish the pass and return to this step.

## Asking the user

Follow
[Never block on the user](../../../internal/prompts/content/skills/attn-workflow/principles/never-block-on-the-user.md):
use `ask` for non-blocking questions and keep working, and call
`turn_open()` only for the escalations in
[Step 4](#4-put-each-unowned-failure-on-the-fastest-clean-path-to-green).

Write every question for a reader with **no context on the run, test, or seed**:

- **Plain problem**: one or two plain sentences explaining what broke or what
  the test and code actually do. Explain every test name or term in plain
  English.
- **Concrete options**: two or three choices with each option's real cost
  (including exact time added to landings, if any) and what each buys.
- **Recommendation and fallback**: state your recommendation, what happens if
  unanswered, and the seed for details.

## Gotchas

- An unacquired macOS job (`cancelled`, `runner_id` 0, no steps) turns
  `Full macOS run` red. In a nightly or release run where no other macOS job
  failed, the workflow `Restart lost macOS jobs` starts it again until six
  hours after the run was created. Leave such a run alone until then, and
  escalate a runner outage if the job is still lost. In any other run, escalate
  it at once. On the Rune fork, an unacquired job fails the
  `fork tests` run without running a test: `scripts/ci-main-red.sh` does not
  report it, and the fork's track is green when its newest run whose jobs all
  ran passed. The next push to the fork's `main` runs macOS again.
- `Acceptance` and `macOS acceptance` also fail in a run that someone cancelled
  by hand. That is no failure of `main`: `scripts/ci-main-red.sh` reads only
  the jobs that started before the cancel.
- Waiting push runs replaced by a newer push conclude `cancelled` with no jobs,
  so a red run covers every commit since the last green run. Release commits
  run in their own concurrency group and are never dropped.
- You own tests still red on `main` and route unowned recovered failures.
  [land-on-main](../land-on-main/SKILL.md) explains how each affects landings.
- Before approving a test-only repair while a live author or plot Orchestrator
  is active on the culprit's seed, confirm whether the product change was
  intentional so a Builder does not weaken a test the author is fixing in
  product code.

## Never

- Edit code, reproduce bugs, revert, or commit yourself (this clone holds no
  work). Route or delegate.
- Re-run CI, a failed job, or a whole run.
- Skip, disable, or quarantine a test.
- Propose or add slow pre-landing gates that tax normal landings.
- Push `main` any way except `land`, or force-push anything.
