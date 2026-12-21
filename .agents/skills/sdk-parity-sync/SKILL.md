---
name: sdk-parity-sync
description:
  Use only when the weekly Claude Agent SDK parity automation starts you, or
  the user asks to move the Agent SDK pin or to check their Claude Code
  against it.
---

# Move the Agent SDK pin

attn's Go port of the Agent SDK (`internal/claudesdk`) mirrors one SDK
release, the pin: `internal/sdkparity/corpus/pin.json` and
`claudesdk.Pinned`. SDK 0.3.N ships with Claude Code 2.1.N, most weekdays.
Each run moves the pin to the newest release, or checks the user's newer
Claude Code against the pin, and lands what passes. The commands and tiers
are in [SDK parity](../../../docs/internal/sdk-parity.md).

Your stake is the seed named in the automation's opening message. Each run
comes to you on the same stake, so leave it open between runs. Note every
outcome on it, with the reports attached
(`attn seed attach <stake> --path <file> --move`).

There is one drift seed at a time, titled "SDK parity drift". Find it with
`attn seed search "SDK parity drift"` and use the result that is planted or
growing. It holds the work a bump left for a person or for port work, as one
item per line, each with one check. A later run rewrites its body for the
newest release (`attn seed export`, then `attn seed edit <id> -m -`) and
adds a check for each new item (`attn seed check add`), so the work collects
in one place. Plant it with
`attn seed plant "SDK parity drift" -m <body> --check <item>...` only when
none is open.

## Start the run

1. Run `git pull --ff-only` in this folder. If this file changed, read it
   again.
2. Run `go run ./scripts/sdk-parity guard`, even when the automation's
   message carries its output: a run the user starts by hand has none. It
   prints `sdk <newest SDK> cli <version> <path>`, the Claude Code that
   `claude_chat_executable` resolves to on this machine, or
   `cli unknown: <reason>`.
3. Compare it with `internal/sdkparity/corpus/pin.json` on `origin/main`:
   - The newest SDK is above the pin's `sdk`: [move the pin](#move-the-pin).
   - Otherwise, `cli` is a 2.1.N above the pin's `cli`:
     [check the user's Claude Code](#check-the-users-claude-code).
   - Otherwise nothing moved. Note the guard's line on your stake. When the
     user started this run, [run the accounts tier](#run-the-accounts-tier),
     then stop.

   When `cli` is unknown or not a 2.1.N, Claude chats on this machine do not
   run a Claude Code that attn can check. Note that on your stake and decide
   on the `sdk` alone.

## Move the pin

1. Make a worktree for the bump, named for the release:

   ```sh
   git fetch origin main
   git worktree add -b sdk-bump-<sdk> ../attn--sdk-bump-<sdk> origin/main
   cd ../attn--sdk-bump-<sdk>
   ```

2. Run the bump and keep its report. It records every scenario ten times at
   the new pin: on ai-sandbox, re-recording SDK 0.3.353 took 4 h 18 min,
   3 h 20 min of it in `frames/ceiling-zero` and
   `frames/result-without-idle`, and `bump --verify` took 37 min. Start it
   in a background terminal and wait for it to end.

   ```sh
   set -o pipefail; go run ./scripts/sdk-parity bump <sdk> 2>&1 | tee bump.txt
   ```

3. When `bump` stops at `bump: classify the N rows above`, classify each row its
   `problem:` lines name in `internal/sdkparity/corpus/classification/<family>.txt`,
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
4. Refresh `internal/fakeagent/journals/claude.accounts.json` and run the
   verification checks. `bump` never runs `account-answers`, so even a bump
   with no classification problems fails
   `TestTheStandInClaudeAnswersTheAccountsThePinnedCLIAnswered` until that file
   matches the new pin:
   - On Linux, where the claude.ai sign-in is a file, run
     `go run ./scripts/sdk-parity account-answers`, then run:

     ```sh
     set -o pipefail; go run ./scripts/sdk-parity bump --verify 2>&1 | tee verify.txt
     ```

   - On macOS, the sign-in lives in Keychain, so `account-answers` cannot run
     there. Run `bump --verify` if `bump` stopped for classification.
     `TestTheStandInClaudeAnswersTheAccountsThePinnedCLIAnswered` will fail
     until `claude.accounts.json` is refreshed on Linux, so treat that failure
     under step 6.
5. Read the reports. `bump.txt` names each recording or `sweep` step that
   failed, each recording the bump rewrote and its changed channels, the
   `identity:` count and any indented `identity:` differences, and the
   manifest's added, removed, changed and doc-changed rows. `verify.txt` ends
   with each check and whether it passed: the port's tests, `live` on the new
   CLI, the floor, `oldest-sdk` and the accounts tier. To list the `ported`
   rows whose hash changed, compare the manifest's changed rows with
   `go run ./scripts/sdk-parity status --rows`.
6. Act on the outcome:

   | Outcome | What you do |
   |---|---|
   | Every check passes, `identity:` reports 0 differences, and there is no new `planned` row, `ported` row with a changed hash, or CHANGELOG entry left `planned` | Land the bump with `land`, as `.agents/skills/land-on-main/SKILL.md` says: `pin.json`, `internal/claudesdk/version.go`, `internal/fakeagent/journals/claude.accounts.json`, the manifest, the classification, the recordings, the fixtures, the sweep and the probes. Name the release in the commit, and the floor's move when `verify.txt` reports one. Note the landed commit on your stake. |
   | Every check passes and `identity:` reports 0 differences, but there are new `planned` rows, `ported` rows with a changed hash, or CHANGELOG entries that need a scenario | Land the bump as above. Plant or update the drift seed with those items. |
   | A recording, `sweep`, or a check failed, or `identity:` reports env differences beyond the SDK version | Land nothing so the pin stays. Plant or update the drift seed with each failure. For an identity change, also open an ask with the `identity:` lines, since attn names itself by those rules (plan s-q7pqgq, D5). |

   A failed `oldest-sdk` means the new CLI no longer serves the pin. Put
   that on the drift seed first.
7. Remove the worktree after the bump lands, or after the drift seed holds
   its failures.

## Check the user's Claude Code

The CLI ships before its SDK, and some CLI numbers never get one. When the
user's `claude` is newer than the pin and no newer SDK exists, land nothing
and check it against the pin:

1. Run the reference at the pin and the port on the user's CLI, with the
   path the guard printed:

   ```sh
   set -o pipefail; go run ./scripts/sdk-parity live --cli <path> 2>&1 | tee live-user.txt
   set -o pipefail; go run ./scripts/sdk-parity oldest-sdk --cli <path> 2>&1 | tee oldest-user.txt
   ```

2. Attach both reports to your stake: they are the drift report.
3. Put any failure on the drift seed. A scenario where `live` fails or where
   the port differs from the reference is a port bug, and a failed `oldest-sdk`
   means the user's CLI no longer serves the pin.

## Run the accounts tier

The accounts tier runs against Anthropic's real API, signed in to the
subscription test account, never to the user's own account (plan s-q7pqgq,
D19). `bump --verify` runs it. In a run the user started where nothing
moved, run it alone:

```sh
set -o pipefail; go run ./scripts/sdk-parity accounts 2>&1 | tee accounts.txt
```

It needs `ATTN_TEST_ACCOUNTS` on this machine. Without it, the tier fails:
note that on your stake and tell the user, and never sign in any other
way. A run that stops before the first prompt because the account is not the
test account is a failure for the drift seed, not something to work around.

## Start a run by hand

The user starts a run with **Run now** on the automation in the automations
drawer, or with `attn automation run <id>`. `attn automation list` names
the automation "Claude Agent SDK parity".
