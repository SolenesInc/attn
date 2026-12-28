---
name: audit-feature-map
description:
  Use only when the feature-map audit automation starts you, or the user asks
  for the audit.
---

# Audit the feature map

The drive-attn skill (`.agents/skills/drive-attn`) and its feature map tell
agents how to reach and drive each attn feature. Whoever changes a feature
should update its map file, but not every change comes with that update. This
audit finds the places where the map is out of date and fixes them.

Each run of the audit is a pass. In a pass, you read every feature's source,
drive every feature on a live instance, and land the map fixes you proved.
Check each feature as a whole. You do not need a separate proof for every
bullet in a feature file.

## Outcomes

Each pass ends with one of these:

- **clean**: you read and drove every feature, and nothing needed fixing.
  Nothing lands.
- **changed**: you fixed the map, and the fixes land on `main` together.
- **blocked**: you couldn't finish, or your fixes couldn't land. Say exactly
  why.

Your stake is the seed named in the automation's opening message. When the
user asks for the audit directly, plant one. At the end, harvest it with
`attn seed harvest <stake> -m "<outcome> at <revision>: <summary>"`.

The next pass scans for new ways in from the last audited revision. That is
the revision recorded by the newest pass that ended clean or changed. A
blocked pass does not move the last audited revision. The blocked pass may
have stopped before its scan for new ways in finished, or before its fixes
landed, so the next pass scans that interval again.

## What you may change

Change only files in `.agents/skills/drive-attn`: its `SKILL.md`, `features/`
and `scripts/`. Don't change attn's code, tests or this skill.

When the map and attn disagree, either the map is out of date or attn has a
bug. Fix the map in the first case. In the second, report the bug and leave
the map describing what attn should do.

## Pass

### 0. Start

Run `git pull --ff-only`. If this file changed, read it again.

Then check whether another pass is running or stopped halfway. Signs of either
are uncommitted changes in the checkout, or an instance named `audit-*` in
`attn instance list`. If you see either, don't touch what you found, because
it might belong to a pass that is still running. Ask the user with `attn ask`
what to do, naming what you found. Then end your turn and leave your stake
open, because closing the stake closes the ask. Start over when the user
answers.

### 1. Check the index

Read `features/README.md` and list the feature `.md` files next to it. Fix the
index where it lists a file that doesn't exist, misses a file, or lists a file
twice.

### 2. Read each feature's source

Start one subagent per feature file, all at the same time. Each subagent only
reads. It never drives an instance and never edits a file. Tell each subagent
to:

1. Read its feature file, its `.drive` file when it has one, and the section
   of `features/README.md` on the form it is in.
2. Read attn's source to learn how people and agents reach the feature today.
3. Check that every shortcut id, palette id, `attn` command, path and scenario
   id the file names still exists.
4. Return a short summary of the feature, the ways in with their source files,
   and anything in the file that looks out of date (with the source that shows
   it). For a card, add the ways in that neither a check nor "By hand" drives.
   For the older form, add one recipe for driving the feature live.

### 3. Combine the results

Check that every feature file got a summary back. Where several recipes of the
older form need the same setup, combine the recipes so you set up once. Check the out-of-date
claims the subagents raised, but don't re-check the parts they found correct.

Then look for ways into features that no map file lists yet. Find the
last audited revision: run
`attn seed search "feature map audit" --limit 50`, read the harvest messages of
the audit stakes, and take the newest revision among those that don't start
with `blocked`. Passes from before these outcomes harvested only when they
finished, so their revisions count. Read the commits that touch `rust/attnd`,
`cli/attn`, `internal/catalog`, `native/crates/attn-app/src/keymap.rs`,
`native/crates/attn-app/src/action.rs`, `native/crates/attn-app/src/palette` or
`internal/prompts/content`, from the last audited revision to your revision.
Count a way in as missing only when you can point at the source that adds the
way in.

### 4. Drive every feature

Do this even when the source reading found nothing. Drive every feature
yourself, one after another, on one instance, as drive-attn describes. Build
with `make build build-pty-host`, and name the instance
`audit-$(date +%y%m%d%H%M)`.

Run `drive <id>` for each feature with a `.drive` file, then its "By hand"
steps. Follow the recipe of each other feature.

Three rules hold for the whole step:

- **Check the instance before trusting it.** Run drive-attn's doctor before
  the first drive and after any drive that fails. Some failures don't show up
  in the doctor, such as an app that stopped responding while the daemon is
  fine. After you run the doctor, go back to the baseline, or clean the
  instance and launch a new one.
- **Keep the evidence safe.** Save the evidence in a folder made with
  `mktemp -d /tmp/drive-attn-audit.XXXX`. After each cleanup, check that the
  folder is still there.
- **Clean up as you go.** When a drive fails, remove what the drive left on
  the instance before the next drive, following `drive-attn` cleanup rules.

When the doctor fails because drive-attn's instructions are out of date, fix
the instructions and try once more. If the doctor still fails, the pass is
blocked.

Don't commit anything until you have finished driving. `bridge` refuses to
drive an app whose source fingerprint changed since the app was built, and a
commit changes the fingerprint. Editing the files you may change here does not,
so edit them without committing.

Some features can't be driven in a given run. Mark such a feature
unreachable and write down what it needs that the run lacks, and what you
tried. The usual reasons:

- It needs input drive-attn's rules forbid here, such as taking focus on a Mac
  someone is using.
- The baseline instance doesn't have it, such as an outpost peer.
  `features/README.md` lists what the baseline has.
- It needs a real external service.
- The permissions denied a step.

Don't work around any of these to reach the feature. If the feature file
doesn't say what the feature needs, fix the file.

After you fix drive-attn's scripts, drive the affected features again to
prove the fix. When all driving is done, run `clean.sh <name>` for each
instance you started.

### 5. Sort the findings

Before you change anything, find out what attn is meant to do: read the
commit that changed the behavior, its seed, `docs/guide` and the glossary.
Then sort each finding:

- **The map is wrong**: the map describes the feature wrongly or leaves out a
  way in. Fix the feature file, and its `.drive` file when it has one.
- **drive-attn can't drive it**: attn works, but the instructions, checks or
  scripts can't reach the feature. Fix them, and when you add a script, say in
  `SKILL.md` how to run it.
- **attn has a bug**: attn doesn't do what it is meant to. Search for an
  existing seed with `attn seed search <words>`. Add a note to the existing
  seed, or plant a new seed with `--discovered-from <stake>`. Use one seed per
  cause. Don't fix the bug in this pass.
- **You can't tell what attn is meant to do**: leave the map as it is, and
  ask the user with `attn ask`. If an audit stake that is still open already
  asks the same question, name that stake in your note instead of asking
  again. Carry on with the other findings while the ask is open.

Never make a recipe or a check weaker so that it passes.

### 6. Finish

If you changed anything, read every changed file whole, commit, and land
with the `land-on-main` skill. Otherwise land nothing.

Pack the evidence folder into a `.tar.gz` and attach it to your stake with
`attn seed attach <stake> --path <file> --move`. Add one note to the stake
with the features you covered, the unreachable ones and what they need, the
map fixes, the seeds you planted or noted, the open asks, and the outcome.

If no ask is open, harvest the stake. Otherwise end your turn and leave the
stake open, because closing the stake closes every ask on it. Each time the
user answers, act on that answer: fix the map and land the fix, or report the
bug, and note what you did. Harvest the stake once no ask on it is open.

Use the `attn` on your `PATH` only for your stake, seeds and asks. Run it in a
shell without drive-attn's prefix, because the prefix points `attn` at the
instance, and the instance doesn't have your stake.

## Install

Only the user installs the automation. Skip this section during a pass.

The automation runs from its own `git clone`, not the user's working
checkout. Fill in the clone's path, and the harness, model and effort of the
Builder role in `attn delegate roles`:

```yaml
api_version: attn.dev/automations/v1alpha1
name: Feature map audit
trigger:
  type: scheduled
  schedule:
    cron: <cron>
    time_zone: Europe/Stockholm
  continuity: fresh
  catch_up: latest
prompt:
  In this folder, run git pull --ff-only, then read
  .agents/skills/audit-feature-map/SKILL.md and run a feature-map audit pass.
launch:
  driver: <harness>
  model: <model>
  effort: <effort>
location:
  type: directory
  path: <clone>
```

Before applying the file, start the harness once in the clone, accept the
harness's folder trust prompt, and quit. Otherwise an unattended Claude run
waits at that prompt while attn shows the run as working, and a Codex run in a
clone no agent has worked in fails before it starts.

Apply the file with
`attn automation apply --file <file> --launch-desktop own --desktop-name "Feature map audit"`.
The automation starts enabled. Run the automation once with
`attn automation run <id>` and read the note on its stake.
