---
name: sdk-parity-sync
description:
  Use only when the weekly Claude Agent SDK parity automation starts you, or
  the user asks to move the Agent SDK pin or to check their Claude Code
  against it.
---

# Move the Agent SDK pin

attn's ports of the Agent SDK mirror one SDK release, the pin:
`internal/sdkparity/corpus/pin.json`, `PINNED` in the Rust port
(`rust/attn-claude-sdk`), which every build carries, and `claudesdk.Pinned` in
the Go port (`internal/claudesdk`). `live`, the floor check and the accounts
tier judge the Rust port, and the tests of `bump --verify` the Go one. SDK
0.3.N ships with Claude Code 2.1.N, most weekdays. Each run moves the pin to
the newest release, or checks the user's newer Claude Code against the pin,
and lands what passes. The commands and tiers are in
[SDK parity](../../../docs/internal/sdk-parity.md).

The automation starts you on the home, a Mac, but a bump runs on ai-sandbox,
so you delegate it to a Builder there. A bump needs Linux: `account-answers`
signs the CLI in through a file, where macOS uses the Keychain, and the corpus
was recorded on linux-amd64. You do the rest of the run yourself. The Builder
follows [Move the pin](#move-the-pin) and the sections it links.

Your stake is the seed named in the automation's opening message. Scheduled
runs come to you on the same stake, so leave it open between runs. A run the
user starts has a stake of its own. Note every outcome on your stake, and
attach the reports you made (`attn seed attach <stake> --path <file> --move`).

## Start the run

1. Run `git pull --ff-only` in this folder. If this file changed, read it
   again.
2. Run `go run ./scripts/sdk-parity guard`, even when the automation's
   message carries its output: a run the user starts by hand has none. It
   prints `sdk <newest SDK> cli <version> <path>`, the Claude Code that
   `claude_chat_executable` resolves to on this machine, or
   `cli unknown: <reason>`.
3. Compare it with `internal/sdkparity/corpus/pin.json` on `origin/main`:
   - The newest SDK is above the pin's `sdk`:
     [delegate the bump](#delegate-the-bump).
   - Otherwise, `cli` is a 2.1.N above the pin's `cli`:
     [check the user's Claude Code](#check-the-users-claude-code).
   - Otherwise nothing moved. Note the guard's line on your stake. When the
     user started this run,
     [run the accounts tier](#run-the-accounts-tier) on `main`, then stop.

   When `cli` is unknown or not a 2.1.N, Claude chats on this machine do not
   run a Claude Code that attn can check. Note that on your stake and decide
   on the `sdk` alone.

## Delegate the bump

1. Look for a bump an earlier run left open, under any stake, with
   `seed_search({query: "Move the Agent SDK pin"})`. If one is planted,
   growing or parked, do not delegate another: note it on your stake. Wait for
   a growing one as in step 3, and tell the user about any other with
   `attn tell`.
2. Delegate the bump, with the newest SDK for `<sdk>`:

   ```text
   delegate({
     brief: "# Move the Agent SDK pin to <sdk>\n\nRead .agents/skills/sdk-parity-sync/SKILL.md in this checkout and follow its section \"Move the pin\", and the sections it links, for SDK <sdk>. Your stake is this seed. Done when the bump is on main or the drift seed holds every failure, and this seed names the landed commit or the drift seed.",
     role: "builder",
     host: "ai-sandbox",
     cwd: "/home/victor/projects/victor/attn",
     new_worktree: true,
     branch: "sdk-bump-<sdk>",
     from: "origin/main",
     authorization: "<the authorization you were given>"
   })
   ```

   Copy the authorization word for word from the automation's prompt, or from
   what the user who asked for the bump allows. If `delegate` refuses
   ai-sandbox as unreachable, note that on your stake, tell the user with
   `attn tell`, and stop. Never run the bump on the Mac instead.
3. End your turn. attn tells you when the Builder's seed moves. When it is
   harvested, note the release and the landed commit or the drift seed on
   your stake, then close the Builder with
   `agent_close({target: "<its session>", reason: "<outcome>"})`. After any
   other move, leave the Builder open and note why it stopped on your stake.

## Move the pin

You are the Builder on ai-sandbox, in a new worktree from `origin/main`, and
your stake is the seed of this bump.

1. Run `uptime` before the bump and again when it ends, and note both on your
   stake. At load 30 to 105 on its 22 cores, 16 scenarios whose ten runs are
   identical on an idle machine differed, so an item for a failed recording
   names the load. Check too that `/tmp/.git` does not exist: the CLI would
   take `/tmp` as every run's project root, and recordings would differ. If it
   exists, find out what made it before you start.
2. Run the bump in a background terminal, keep its report, and wait for it
   to end. It records every scenario ten times at the new pin, so expect
   over an hour on ai-sandbox. On SDK 0.3.353 there, `bump --verify` took
   37 min.

   ```sh
   set -o pipefail; go run ./scripts/sdk-parity bump <sdk> 2>&1 | tee bump.txt
   ```

3. When `sweep` fails because a new option or value has no case, add it to the
   field's generator in `scripts/sdk-parity/sweep_generators.go`, or add a
   generator for a new field, in this bump. The report says
   `has no sweep generator` or `appears in no sweep case`. Then run
   `go run ./scripts/sdk-parity sweep`. When it passes, the failure in
   `bump.txt` is settled and does not count under step 8. Any other `sweep`
   failure is a failed check there.
4. When `bump` prints `problem:` lines, classify each row they
   name in `internal/sdkparity/corpus/classification/<family>.txt`,
   by the statuses in [Classification](../../../docs/internal/sdk-parity.md#classification):
   - A row a glob covers needs nothing because it never shows as a problem. For
     a new member of a type the port carries raw that no glob covers, write
     `passthrough` with the reason the type's other members give.
   - For a CHANGELOG entry (`changelog:<version>#<n>`), read it in
     `~/.cache/attn-sdk-parity/changelog/CHANGELOG.md`. Write
     `ported <Go identifier>` when the port and an existing scenario already
     cover it, `not-ported <reason>` when it touches surface the port leaves
     out (D6), or `not-applicable <reason>` when the pipe between the SDK and
     the CLI does not change. Otherwise write `planned <what a scenario must show>`
     in the family whose rows it touches.
   - For a new `Options` field, `Query` method, control subtype, stdout kind or
     capture, write `planned <note>` in its family unless it is plainly no part
     of the contract.
   - For a line that names a row the manifest lost, delete the line.

   Ask the user only when a row needs a decision, such as an option attn
   might choose never to port.
5. Refresh `internal/fakeagent/journals/claude.accounts.json` and run the
   verification checks. `bump` never runs `account-answers`, so even a bump
   with no classification problems fails
   `TestTheStandInClaudeAnswersTheAccountsThePinnedCLIAnswered` until that file
   matches the new pin. `account-answers` uses a made-up sign-in and
   reaches no host. When it fails, treat that as a failed check under step 8.

   ```sh
   go run ./scripts/sdk-parity account-answers
   set -o pipefail; go run ./scripts/sdk-parity bump --verify 2>&1 | tee verify.txt
   ```

   When a test fails only because it names a value of the old recordings, such
   as the default model or a token count, give it the value the new recording
   shows and run `bump --verify` again.

6. Read the reports. `bump.txt` names each recording or `sweep` step that
   failed, each recording the bump rewrote and its changed channels, the
   `identity:` count and any indented `identity:` differences, and the
   manifest's added, removed, changed and doc-changed rows. `verify.txt` ends
   with each check and whether it passed: the tests, `live` on the new CLI,
   the floor and `oldest-sdk`. To list the `ported` rows whose hash changed,
   compare the manifest's changed rows with
   `go run ./scripts/sdk-parity status --rows`.
7. If [the drift seed](#the-drift-seed) is open, check each item an earlier bump
   left on it against the new recordings, and port nothing in this bump. Note
   on the drift seed which items still differ and which ones no recording
   shows.
8. Move both reports to your stake, because `land` refuses untracked files:
   `attn seed attach <stake> --path bump.txt --move`, and the same for
   `verify.txt`. Then act on the outcome.
   [The drift seed](#the-drift-seed) says how to find, plant and update it.
   Before you land, commit the bump and
   [run the accounts tier](#run-the-accounts-tier) on its branch. It costs
   money, so run it only when everything else would land.

   | Outcome | What you do |
   |---|---|
   | Every check and the accounts tier pass, `identity:` reports 0 differences, and there is no new `planned` row, `ported` row with a changed hash, or CHANGELOG entry left `planned` | Land the bump with `land`, as `.agents/skills/land-on-main/SKILL.md` says: `pin.json`, `internal/claudesdk/version.go`, `rust/attn-claude-sdk/src/claudesdk/version.rs`, `internal/fakeagent/journals/claude.accounts.json`, the manifest, the classification, the recordings, the fixtures, the sweep, its generators when step 3 changed them, the tests step 5 changed, and the probes. Name the release in the commit, and the floor's move when `verify.txt` reports one. Note the landed commit on your stake. |
   | Every check and the accounts tier pass and `identity:` reports 0 differences, but there are new `planned` rows, `ported` rows with a changed hash, or CHANGELOG entries that need a scenario | Land the bump as above. Plant or update the drift seed with those items. |
   | A recording, `sweep`, a check or the accounts tier failed, or `identity:` reports env differences beyond the SDK version | Land nothing so the pin stays. Plant or update the drift seed with each failure. For an identity change, also send the user the `identity:` lines with `attn tell`, since attn names itself by those rules (plan s-q7pqgq, D5). |

   A failed `oldest-sdk` means the new CLI no longer serves the pin. Put
   that on the drift seed first.
9. Harvest your stake with the landed commit or the drift seed as the reason.

## The drift seed

There is one drift seed at a time, and its title starts with "SDK parity
drift". Find it with `attn seed search "SDK parity drift"` and use the result
that is planted or growing. It holds the work a bump left for a person or for
port work, as one item per line, each with one check. A later run rewrites its
body for the newest release (`attn seed export`, then
`attn seed edit <id> -m -`) and adds a check for each new item
(`attn seed check add`), so the work collects in one place. Plant it with
`attn seed plant "SDK parity drift" -m <body> --check <item>...` only when
none is open.

## Check the user's Claude Code

The CLI ships before its SDK, and some CLI numbers never get one. When the
user's `claude` is newer than the pin and no newer SDK exists, land nothing
and check it against the pin:

1. Run the reference at the pin and the Rust port on the user's CLI, with the
   path the guard printed:

   ```sh
   set -o pipefail; go run ./scripts/sdk-parity live --cli <path> 2>&1 | tee live-user.txt
   set -o pipefail; go run ./scripts/sdk-parity oldest-sdk --cli <path> 2>&1 | tee oldest-user.txt
   ```

2. Attach both reports to your stake: they are the drift report.
3. Put any failure on [the drift seed](#the-drift-seed). A scenario where
   `live` fails or where the port differs from the reference is a bug in the
   Rust port, and a failed `oldest-sdk` means the user's CLI no longer serves
   the pin.

## Run the accounts tier

The accounts tier runs against Anthropic's real API with a short-lived token
that only its GitHub job can get. Never run it on a machine, and never sign a
scripted run in to a subscription (plan s-q7pqgq, D19).

1. For a bump, push its branch: `git push origin HEAD:sdk-bump-<sdk>`.
2. Start the job from `main`, naming the branch to test, or `main` when nothing
   moved. It prints the run's URL, which ends in the run's id:

   ```sh
   gh workflow run sdk-parity-accounts.yml --repo SolenesInc/attn --ref main -f ref=<branch>
   ```

3. Wait for it in a background terminal with
   `gh run watch <id> --repo SolenesInc/attn --exit-status`.
4. Download its report with
   `gh run download <id> --repo SolenesInc/attn --dir <folder outside the checkout>`,
   attach `accounts.txt` to your stake, and note the run's URL and tokens.
5. Delete the pushed branch, whatever the outcome, so a later bump can push it
   again: `git push origin --delete sdk-bump-<sdk>`.

When scenarios fail with `Token exchange failed`, the rule in the Claude
Console does not accept the job: note the error on your stake, tell the user
with `attn tell`, and land nothing. The Console's authentication history
shows the user why. A run that stops before the first prompt, because the CLI
did not sign in with the job's token alone, is a failure for the drift seed, not
something to work around.

## Start a run by hand

The user starts a run with **Run now** on the automation in the automations
drawer, or with `attn automation run <id>`. `attn automation list` names
the automation "Claude Agent SDK parity".
