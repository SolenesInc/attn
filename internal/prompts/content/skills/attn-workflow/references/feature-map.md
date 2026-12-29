# Feature map

Principles this process relies on: [Prove it works](../principles/prove-it-works.md), [Build the lever](../principles/build-the-lever.md), [Derived things must earn their place](../principles/derived-things-must-earn-their-place.md), [Experience first](../principles/experience-first.md). Read them before you start. [The skill's index](../SKILL.md#principles) lists the rest.

Build a feature map as a `drive-<app>` skill in the repository's existing skill folder, such as `.claude/skills/` or `.agents/skills/`. Use `drive-<app>` even when the user asks for a verification skill. Write for an agent that reads the skill mid-task and has never seen the product. Inside the skill, the map pairs each feature's runnable checks with a card that says what the feature is, lists its ways in, and covers what checks cannot show.

## Learn how the product runs

Answer these questions from the codebase, and ask the user only what you cannot observe:

- **Audiences.** Who uses the product and their ways in. People use interfaces such as screens, keys, menus, or a shell CLI. Agents are programs the product runs, serves, or receives calls from. They use the product's CLI, API, or the prompts the product sends. Maintainers, human or agent, change the product and read `drive-<app>`.
- **Run.** How the product starts locally from documented commands, including ports, environment variables, data folders, seed data, and sign-in.
- **Isolate.** How to isolate an instance from the user's, with a separate data folder, ports, and profile. If two instances cannot run side by side, state that in the skill.
- **Outside boundaries.** What the product reaches outside itself, such as agent binaries, external services, and the network, plus existing repository fakes. When a boundary lacks a fake, ask the user whether to build one or leave features behind that boundary unreachable. Put the reason on each affected card under `## By hand`, the section for ways in that no check can drive. Never point an instance at a real external service without user approval.
- **Drive.** Which repository harnesses, such as browser drivers, terminal harnesses, protocol clients, and end-to-end tests, reach each audience's ways in. Use those harnesses, and fall back to a generic recipe only where no harness exists.
- **Observe.** What evidence each way in gives: screenshots, terminal output, response bodies, exit codes, logs, and a second view of stored state.

If the checkout does not build or start, fix it or report why before you write the skill.

## Ask the user what the features are

Before you describe features, ask which features exist and what each is for, in the user's words. Propose a candidate list of features and ways in, built from the codebase, for the user to correct. A subagent can build that list.

If the user asks you to draft instead, use words from product docs, the glossary, or the README, and present the draft for review. When you add features to an existing map, match its entries and keep each addition a small diff for review. If a map has prose steps, offer to convert the map to cards and checks. Run each step as you convert it, because old steps are often wrong. Delete the old steps once checks cover them.

## Write the skill

Write `SKILL.md` with frontmatter: `name: drive-<app>`, and a `description` that names the product, its ways in, and when to use the skill. Write these sections with real commands and no placeholders:

- **Launch.** Give commands that start a fresh isolated instance with fakes at outside boundaries. Confirm readiness, including migrations and seed data, not only a live process. For a short-lived CLI, build it once here and isolate each run.
- **Doctor.** Give one read-only command that confirms four things: the process is up, the process runs this checkout's build, the process owns its port and data folder, and the fakes answer. For a short-lived CLI, confirm this checkout's build and any fakes. Run the doctor first and whenever something looks wrong.
- **Drive.** List the harness for each audience's way in, what that harness reaches, and the single command that runs a feature's checks. Prefer stable handles, such as accessible names, test ids, command names, and entity ids, over coordinates and tab order. Wait on real signals, not fixed delays. On the user's machine, drive without taking focus or covering the screen. If a harness cannot, fix it and never skip the step.
- **Evidence.** Name the evidence folder and what to capture for each way in, including the action, resulting state, and side effects from a second view. Drive the real path, never internal setters or test-only endpoints, and use fakes only at outside boundaries. When a safe mode, such as a dry run, replaces the real path, observe what the mode skips instead of trusting its name. Proof through one way in is incomplete while the card lists others. Report an unreachable way in with the command tried and the failed precondition.
- **Cleanup.** Give commands that stop what the run started, never by process name or pattern, and remove instances and scratch state, never the evidence.
- **The feature map.** Give these steps for any change. Read `features/README.md` and the cards for touched features, then run those features' checks. Drive any changed behavior that no check covers, each applicable context, and any affected steps under `## By hand`. A context is a condition that changes behavior, such as a restart, platform, remote machine, tenant, or profile. Update a feature's card and checks in the same change that alters a way in or a behavior the card or checks state. When the map and the product disagree, decide which is wrong. Fix drift in the map. Report a product regression, and never edit the map to match it. Add any unlisted trap under `## Traps`. A trap is anything that wastes or invalidates a run, or misleads about the result.

Add guards in **Launch** when these hazards apply:

- Keep one live run per checkout so another build cannot replace the binary mid-run.
- When an agent drives a product it runs inside, clear inherited identity variables from the instance's environment. Otherwise the instance can treat the agent's shell as the instance's own session.

Make every helper script in the skill executable, and show in `SKILL.md` how to run it.

## Write the map

Create `features/README.md` in the skill folder, with each feature's `<feature>.md` card and checks file in `features/`. Put every runnable step into a check, not on the card. Use and link to terms in the glossary or domain docs instead of redefining them. Do not add ownership globs, completeness checks, or links derived from test coverage.

Include these parts in `features/README.md`:

- The map's purpose and audiences.
- Baseline preconditions: the isolated instance from **Launch** with the doctor passing. When a feature needs realistic data, note that on its card under `## Traps` and copy real data out, read-only. Never drive the user's real instance.
- The card and check formats below, plus the words that checks use: short functions for repeated actions or observations.
- The product's contexts.
- An index with one line per feature: its audiences and purpose in the user's words.

### The card

Keep each card to one or two screens, with these parts in order:

1. `# <Name>` and one short paragraph from the user's view on what the feature is and what it is for.
2. Ways in, with **People** and **Agents** always present. When an audience has no way in, write "None." so the gap shows. Add **Triggers** when something starts the feature on its own, such as a schedule or event.
3. `## Differs`: how each relevant context changes the feature, plus rules that no check shows, such as an order or limit. Skip unchanged contexts.
4. `## Traps`: traps for this feature, including what looks broken when fine or right when wrong.
5. `## By hand`: ways in that no check can drive, such as sign-in with a real account. State why no check drives each one, what each needs, and what proves it works.

When you list ways in, look for gaps: an action with no undo or with no view for the other audience, such as an agent action people cannot see in the app. Report each gap to the user.

Omit what checks, help, or code search already show, such as flags, source paths, and test lists. Pick a size limit for cards and enforce it with a repository test or linter.

### The checks

Give each check a title that states what holds for the person or agent, and lines that act on the product and observe the result:

```
drive "Typing narrows the list, and Enter opens the first match"
  key search.open
  text "invoice"
  named results.count "1 of *"
  key Enter
  shows invoice.page
```

Follow these rules for checks:

- Write checks in the language of the harness that drives the running product. If no harness drives it, write checks in Bash.
- Put repeated actions and observations into words, such as `text` and `shows` above. A word that observes waits for a real signal up to a deadline. If the deadline passes, the word fails the check and prints what it observed.
- Provide one command to run a feature's checks on the instance, or filter them by words in the title. The command prints each title and result and exits non-zero on failure. If the harness lacks that command, add one. For Bash checks, copy [drive.sh](feature-map/drive.sh) into the skill folder and put checks in `features/<feature>.drive`. `drive.sh` provides `run`, `exits`, `prints`, `lacks`, `becomes`, and `wait_until`, and loads extra words from `words.sh` beside `drive.sh`. `run` saves a command's output and exit code for `exits`, `prints`, and `lacks`. `lacks` passes even when the command crashes, so pair `lacks` with `exits` or `prints`. `becomes` repeats a command until the command prints the expected text. When a line asserts without those words, end it with `|| fail "<what was expected>"`. Without `|| fail`, Bash does not fail the check when `! command`, `a && b`, or `[[ … ]]` fails.
- Make each check stand alone. Each creates its own state, undoes what could disturb other checks, and passes again on the same instance even when other state exists. Checks share only setup lines before the first check, and those lines run once.
- Ask whether each check would fail if the behavior it tests broke. Text already on screen, or a value read before a wrong write takes effect, proves nothing.
- Cover every way in at least once, in a check, under `## By hand`, or with a link to the feature that owns that way in.
- When the instance lacks what a check needs, let the check fail and note why under `## Traps`. Never weaken a check to make it pass.

See [notes.md](feature-map/features/notes.md) and [notes.drive](feature-map/features/notes.drive) for a finished card and Bash checks for an invented CLI.

## Prove the skill

Follow the skill once: launch an isolated instance, run the doctor, and pick features that together cover each audience's reachable ways in. Run those features' checks twice on the same instance, do their reachable `## By hand` steps, and capture the evidence. Clean up, and confirm that the evidence survived. Break one behavior in a scratch copy and confirm that the behavior's check fails. Fix anything wrong in the skill, and clean up after each failed attempt so nothing stays running.

If you used a stand-in, such as a local stack instead of a remote machine, list every real-run step the stand-in skipped or replaced. Those steps stay unproven until a real run covers them.

## Keep the map current

Follow [Derived things](derived-things.md). Do not write a separate `verify-<thing>` skill, because **The feature map** in `SKILL.md`, [Implementation](implementation.md), and [Review](review.md) already cover running checks and updating the map during changes.

To catch drift from dependencies, outside services, or commits made without the skill, suggest that the user schedule an attn automation. Propose that the automation run every feature's checks, do reachable `## By hand` steps, fix drift in the map, and report product regressions.

## Hand over the skill

Hand over the skill, the run's evidence, any gaps you found, any steps a stand-in left unproven, and the automation you suggested.
