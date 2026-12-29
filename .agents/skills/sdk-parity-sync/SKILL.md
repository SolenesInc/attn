---
name: sdk-parity-sync
description:
  Use when the Agent SDK upgrade question automation starts you, or when the
  user asks to check or upgrade attn's Claude Agent SDK pin.
---

# Upgrade attn's Claude Agent SDK pin

attn's Rust port (`rust/attn-claude-sdk`) mirrors one Agent SDK release, the
pin (`internal/sdkparity/corpus/pin.json` and `PINNED` in
`rust/attn-claude-sdk/src/claudesdk/version.rs`). attn upgrades the pin only
when a newer SDK changes something attn wants or needs, and only when Victor
says yes. See [SDK parity](../../../docs/internal/sdk-parity.md) for the
commands and invariants. Known differences that attn does not reach live on
seed `s-mgx9k5`.

Never sign a scripted Claude Code run in to a subscription account, test
accounts included. Run Claude Code only against attn's fake API. Never open
`sdk.mjs`, `core.mjs`, or the `claude` binary.

## 1. Read the findings and ask Victor

When `Agent SDK upgrade question` starts you, read the newest output of
`Agent SDK check` first:

1. Run `git pull --ff-only` in this checkout. If this file changed, read it
   again.
2. Find `Agent SDK check` with `attn automation list` and read its latest
   output with `attn automation output <id>`. (When started by hand with no
   recent check output, build `scripts/sdk-parity` and run `sdk-parity check`.)
3. Open **one** `ask` to Victor with:
   - the candidate SDK version and the current pin
   - each new finding from `check` (differing scenarios, sweep or transcript
     cases, added or removed top-level `Options` fields, `Query` methods,
     exported functions, hook events, control requests, stdout kinds, env
     identity changes, or `oldestDesktopSdk` movement)
   - the relevant CHANGELOG lines since the pin, and whether any item is
     already tracked on seed `s-mgx9k5`
   - two choices: **Upgrade now** or **Leave the pin as it is**
   - what waits on the answer, and that nothing moves until he answers

Do not start an upgrade or delegate a Builder before Victor says yes. Do not
propose the accounts tier unless the findings touch something the fake API
cannot show, such as sign-in or the list of models.

If Victor chooses **Leave the pin as it is**, note the decision on your stake
(and update `s-mgx9k5` if there is a new verified difference attn chooses not
to port yet), then finish.

## 2. Upgrade the pin on a yes

Upgrades run on Linux (`ai-sandbox`) because the corpus recordings and `verify`
target `linux-amd64`. If you are on the Mac, delegate this section to a Builder
on `ai-sandbox` in a new worktree from `origin/main` (passing Victor's
authorization).

1. Run `uptime` before starting and again when done, and check that `/tmp/.git`
   does not exist (otherwise Claude Code treats `/tmp` as the project root).
2. Move the pin and re-record only scenarios that changed
   ([Commands](../../../docs/internal/sdk-parity.md#commands)):

   ```sh
   go run ./scripts/sdk-parity upgrade <sdk>
   ```
3. If `sweep` failed because of a new `Options` field or string literal, add
   the generator or value in `scripts/sdk-parity/sweep_generators.go` and rerun
   `go run ./scripts/sdk-parity sweep`.
4. Classify every new or removed row in
   `internal/sdkparity/corpus/classification/<family>.txt` using
   [Classification](../../../docs/internal/sdk-parity.md#classification):
   - Use `ported`, `passthrough`, `not-ported`, `not-applicable`, or `planned`.
   - Delete lines for rows the manifest removed.
   - Run `go run ./scripts/sdk-parity probes`, record any new or updated probes
     with `go run ./scripts/sdk-parity record <probe ...>`, and rerun
     `go run ./scripts/sdk-parity manifest <sdk>`.
5. Port any needed SDK change in `rust/attn-claude-sdk`, and add scenarios for
   any new feature attn wants. Record any remaining known difference that attn
   does not reach on seed `s-mgx9k5`.
6. Run verification (under 10 minutes on `ai-sandbox`):

   ```sh
   set -o pipefail; go run ./scripts/sdk-parity verify 2>&1 | tee verify.txt
   ```

   - If `live floor CLI` fails because the upgraded port no longer supports
     `FLOOR`, raise `FLOOR` to the new pin's CLI in `pin.json` and
     `rust/attn-claude-sdk/src/claudesdk/version.rs`, rerun
     `go run ./scripts/sdk-parity manifest <sdk>`, drop obsolete CHANGELOG
     classification lines, and rerun `verify`. Do not search for an exact
     intermediate floor release.
   - Run `go run ./scripts/sdk-parity account-answers` only if `initialize`
     account shapes changed or if `FLOOR` rose above the `cli` version in
     `internal/fakeagent/journals/claude.accounts.json`.
7. Move `verify.txt` onto your stake (`attn seed attach <stake> --path verify.txt --move`),
   land the upgrade on `main` with `land`
   ([land-on-main](../land-on-main/SKILL.md)), note the landed commit and
   `uptime` output on your stake, and harvest.

## Optional: accounts tier (by hand only)

Run the [accounts tier](../../../docs/internal/sdk-parity.md#the-accounts-tier)
only when Victor asks or when an upgrade touches what the fake API cannot show:

1. Push the upgrade branch: `git push origin HEAD:sdk-upgrade-<sdk>`.
2. Start the workflow from `main`:

   ```sh
   gh workflow run sdk-parity-accounts.yml --repo SolenesInc/attn --ref main -f ref=sdk-upgrade-<sdk>
   ```

3. Watch the run, download `accounts.txt` from the artifact outside the
   checkout, attach it to your stake, and delete the temporary branch:
   `git push origin --delete sdk-upgrade-<sdk>`.
