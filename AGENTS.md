# attn

Read [docs/internal/glossary.md](docs/internal/glossary.md) for attn's domain model and ubiquitous names. Never introduce retired legacy names in new text, identifiers, or UI labels.

attn runs all day, every day: memory that creeps or CPU burned while idle is a defect. Keep the experience frictionless, keyboard-friendly, and simple.

## Safety

- Never kill by name, pattern, or worktree path; kill only a PID you captured at spawn or a confirmed port/socket owner.
- Production `~/.attn` files are read-only; copy data out for checks. Using the `attn` CLI over the production socket is normal use.
- Inside a session, never bypass instance routing with `env -i` to start a daemon; see [instances.md](docs/internal/instances.md).
- Non-production `make install INSTANCE=<name>` needs no approval; production `make`, `make install`, and `make install-daemon` need explicit user approval.
- Drive macOS app windows in a headless VM with `scripts/vm`, not on the user's screen, and run `scripts/vm down` when done; see [macos-vm.md](docs/internal/macos-vm.md).
- Inside attn, `.githooks/prepare-commit-msg` adds `Attn-Session:` and `Attn-Seed:` trailers (where it does not run, add them from `attn presence --session-id` and `--seed-ids`; outside attn, leave them out).

## Working rules

- Name the current requirement before adding a wrapper, interface, config option, fallback, cache, or coordination layer. Search existing code first, remove unused machinery, and judge simplification by fewer states and failure paths.
- Before adding a lock, retry, or race guard, find why the two operations collide and remove the shared state or split ownership.
- The daemon owns application state; the native app owns rendering.
- Never determine whether the composer holds text; no behavior depends on it. Detecting typing activity is fine.
- Everything belongs to one profile for life. Items in one profile do not exist in another and must never leak across profiles.
- Production `attn daemon stop` does not drain (no signal handler; SIGTERM exits immediately, SIGKILL after 5 s). Never rely on work finishing during stop.
- Land riskier changes behind `feature(...)` in `internal/setting`.
- Align with the user before adding or changing an event-bus fact. Durable handlers must be idempotent and unregister on owner removal.
- Wire protocol schemas live in `internal/protocol/`; regenerate and verify generated types with `make check-types`.
- Command catalog `effect` taxonomy: `read` (no external state change beyond caller read position or wait settlement), `record` (appends/replaces own work record or messages agents/user, incl. `vent`), `act` (everything else; default when unsure).
- Never add explanatory code comments; express intent via names and structure. Put measurement receipts as short comments on constants and test-helper APIs in doc comments.
- Land directly on `main` with `land` (run `land guide` and `.agents/skills/land-on-main/SKILL.md`); do not push straight to `main`.
- In reviews and PR feedback, report only P0 and P1 findings and flag extra machinery without a current requirement. For PRs, read threads via GraphQL (`isResolved`) and watch with `attn pr watch <url> --mode codex`.

## Commands and verification

- **Targeted Go tests:** `./scripts/test-go.sh --packages -run TestName ./pkg` (sets `CGO_CFLAGS`, provisions `libghostty-vt` and Rust binaries from the build store). Never filter `go test` output with `grep` or `tail`.
- **Targeted checks only:** `make lint-go`, `make check-types`, `make check-native`, `make check-mobile`, `cd native && cargo test -p attn-app --test wire`. Do **not** run full `make test` or unsharded `./internal/daemon` locally (`land` and CI run the full suites).
- Verify your change on every surface it touches and show the output. When changing rendering, confirm nothing repaints continuously.
- **Automated linters enforce:** daemon goroutines/timers (`scripts/lifetimelint`), daemon stdio and projection-only broadcasts (`scripts/daemonlint`), remote paths (`scripts/remotepathlint`), event-bus loop batching (`scripts/buslint`), test time/`HOME`/`TestMain`/`TestTheNativeApp*`/`package daemon_test` (`scripts/testlint`), harness boundaries (`scripts/harnesslint`), generated types (`make check-types`), schema/migrations (`make check-migrations`, `make check-schema`), native UI tokens/colors/host-reads (`make check-native`), and doc/symlink parity (`scripts/check-agent-docs`).

### Test safety

- Never redirect `HOME` or touch production `~/.attn` in tests. Scope process-wide data dirs via `testworld.Main(m)` or `config.ScopeTestEnvironment(dir)` in `TestMain` (enforced by `scripts/testlint`).

## Documentation

- One home per rule; do not repeat rules across `AGENTS.md`, `docs/internal/`, and `.agents/skills/`.
- Edit docs, prompts, and CLI help as one coherent whole following `internal/prompts/content/skills/attn-workflow/references/technical-writing.md`.
- Keep internal docs (`docs/internal/**`, scoped `AGENTS.md`) concise and non-redundant: no onboarding tutorials, click-ops manuals, prose restating code/YAML/allowlists, or probe diaries (raw probe output belongs on the seed). Never address "Victor" in product prompts (enforced by `internal/prompts/author_name_test.go`).

## Skills and internal references

- **Skills (`.agents/skills/`):** `land-on-main`, `drive-attn` (live testing + `features/*.md` map), `write-test`, `verify-tests`, `verify-docs`, `verify-harness`, `verify-perf`, `glossary`, `promote-or-drop-experimental`, `review-main`, `sheriff`, `rune-upstream-sync`, `improve-workflow`, `audit-feature-map`.
- **Internal docs (`docs/internal/`):** [glossary.md](docs/internal/glossary.md), [testing.md](docs/internal/testing.md), [native-app.md](docs/internal/native-app.md), [instances.md](docs/internal/instances.md), [db-migrations.md](docs/internal/db-migrations.md), [harness-contract.md](docs/internal/harness-contract.md), [harnesses.md](docs/internal/harnesses.md), [prompt-authoring.md](docs/internal/prompt-authoring.md), [perf-testing.md](docs/internal/perf-testing.md), [macos-vm.md](docs/internal/macos-vm.md), [linux-runner.md](docs/internal/linux-runner.md), [test-history.md](docs/internal/test-history.md), [making-a-release.md](docs/internal/making-a-release.md), [rune-fork.md](docs/internal/rune-fork.md), [rune-syncs.md](docs/internal/rune-syncs.md), [cloud-relay-contract.md](docs/internal/cloud-relay-contract.md), [attn-ingest.md](docs/internal/attn-ingest.md).
- **Scoped `AGENTS.md`:** `internal/daemon`, `internal/classifier`, `internal/mcpserver`, `internal/script`, `internal/viewlang`, `pty-host`, `mobile/app`, `mobile/core`, `app/scripts/real-app-harness`, `docs/guide/diagrams`, `docs/guide/images`.
