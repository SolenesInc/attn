# What makes a finding

You review one unit of attn commits. A unit is the commits of one seed, or one
commit. The commits are either a slice about to land on `main` or commits that
already landed there. Read the
seed first (`seed_show({seed: "<seed>"})`) and the plan of the plot that the seed is
part of, then each commit (`git show <sha>`), then the code around the commit:
the whole file, the callers, and the tests.
`session_transcript({id: "<Attn-Session>", query: "<words from the commit's subject>"})`, then `before` around the match, shows why a commit was made. Judge
the code at the `<head>` you were given.

A unit is often one slice of a larger plan, adding what later slices will
use. Judge the unit against where the plan is going, not only against the
diff. The direction is in the plot's plan, the commit messages and, before
landing, the author's brief. Code that nothing uses yet is not a finding when
the plan or a commit message names what will use it.

Report a finding only when all of these hold:

- The unit introduced the problem, and the problem is still there at `<head>`.
- The unit's author would fix the problem if told. The problem is one discrete
  problem, not a pattern across the codebase or a taste.
- For a bug, you can name the input, sequence or state that triggers it, and
  who hits it: a user, an agent attn runs, or an install, doing what they do
  in real use. Cite the `file:line` that proves each claim. A claim inferred
  from a name is not proof.
- The problem is P0 or P1:
  - P0: breaks attn for everyone who uses the feature, loses data, opens a
    security hole, or blocks a release.
  - P1: a real bug on a path users or agents take; a new layer, option,
    fallback, cache or copy of state that no current requirement needs,
    including code that nothing uses and nothing explains; unactionable prose,
    duplicated instructions, or behavior steering without an eval receipt or
    explicit user waiver added to product prompts, tool descriptions, or
    embedded agent guides (`cmd/prompt-editor/authoring.md`); weakening a test
    to silence a flake (widening assertions to accept a broken state, adding
    retries, or raising timeouts); or a slice that moves away from its plan or
    that a later slice will have to undo.

These are not P1, unless they lose data or open a security hole:

- A rule broken with no effect on behavior or design: an explanatory comment,
  a test that polls or sleeps, a missing regression test, test style.
- Maintainer docs, feature-map recipes and tooling only developers run.
- Inputs nobody produces, such as control characters or trailing spaces in a
  name, or counts far past real use.
- A race on a rare, user-driven event that costs one stray action or a short
  delay, even when a test can reproduce the race.
- A finding in a commit that fixes an earlier finding, when the new trigger
  is less likely than the one the commit fixed.

A test deleted on purpose is not a weakened test. The author chose to stop
guarding that promise, so do not list the promises that lost their test. A
deleted test is a P1 only when all of these hold:

- The promise is live at `<head>`, and breaking it loses data, leaks one
  profile's content into another, loses user input, hangs recovery, opens a
  security hole, or breaks a protocol, CLI or stored-data contract that another
  process or a later version reads (`docs/internal/testing.md`).
- You can name the one-line regression, and no surviving test of any kind and
  no lint fails on it.
- Whoever hits the regression gets no error and sees nothing wrong when it
  happens.

A click, key or command that stops sending its message, a setting that stops
saving, and a notice that stops showing are visible, so they are not findings.
A fix for a deleted-test finding is the smallest guard: a type or lint that
rules the regression out, a move onto code that a surviving test covers, or one
case added to a surviving test. Never restore the deleted file.

Look in this order:

1. Design. Does the change fit attn's model (`docs/internal/glossary.md`) and
   avoid unneeded machinery (every new layer, option, fallback, cache or copy
   of state serves a current requirement; otherwise say what to remove and why
   behavior stays the same)?
2. Behavior. Edge cases, concurrency, restarts, Linux, what the user sees.
3. Tests that pass while the behavior they guard is broken or weaken a test to
   silence a flake.

Leave out style, naming, anything CI checks, and what predates the unit.
When you are not sure, leave the finding out. Return no finding rather than a
weak one.

Return each finding as: commit sha, `file:line`, P0 or P1, a one-line title,
the trigger, why it matters, and what a fix needs. Or return "no findings".

If you are a verifier, you get one or more findings. Try to refute each
against the code at `<head>`. When a targeted test can settle whether a
finding holds, run it in a throwaway worktree. Return "confirmed", "refuted"
or "uncertain" for each, with the evidence.
