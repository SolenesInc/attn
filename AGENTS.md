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
- The daemon is Rust, in `rust/`. The Go in `internal/` and `cmd/` serves the tests that judge it (`cmd/attnd`, `internal/daemon`), generators that write Rust from it, and tools not yet ported to Blood; no build carries it.
- Write a new tool, generator or check in Blood, in `blood/<name>/`, and run it with `./scripts/blood run <name>.main`. Do not add a Go program. When a Go tool needs a rewrite, port it to Blood instead. Building attn must not need Blood, so commit what a generator writes.
- Modules are a set of primitives that give attn functionality. When you extend or change them, build primitives that any module can use, built-in or not, with modules as a whole in view, and then use them in your work. Never add one that serves a single feature.
- Never determine whether the terminal composer holds text. No behavior depends on it. Detecting typing activity is fine.
- Everything belongs to one profile for life. Items in one profile do not exist in another and must never leak across profiles.
- Production `attn daemon stop` does not drain (no signal handler; SIGTERM exits immediately, SIGKILL after 5 s). Never rely on work finishing during stop.
- Land riskier changes behind `feature(...)` in `internal/setting`.
- Align with the user before adding or changing an event-bus fact. Durable handlers must be idempotent and unregister on owner removal.
- Wire protocol schemas live in `internal/protocol/`; regenerate and verify generated types with `make check-types`.
- Never add explanatory code comments; express intent via names and structure. Put measurement receipts as short comments on constants and test-helper APIs in doc comments.
- Land directly on `main` with `land` (run `land guide` and `.agents/skills/land-on-main/SKILL.md`); do not push straight to `main`.
- In reviews and PR feedback, report only P0 and P1 findings and flag extra machinery without a current requirement. For PRs, read threads via GraphQL (`isResolved`) and watch with `attn pr watch <url> --mode codex`.

## Commands and verification

- **Targeted Go tests:** `./scripts/test-go.sh --packages -run TestName ./pkg` (sets `CGO_CFLAGS`, provisions `libghostty-vt` and Rust binaries from the build store). Never filter `go test` output with `grep` or `tail`.
- **Targeted Rust tests:** `cd rust && cargo test --locked -p <crate> <test name>`, and the same in `native/` (`-p attn-app --test wire <test name>`). For `attn-testworld`, `scripts/testworld.sh <test name>`, which builds the programs its tests start.
- **Targeted checks:** `make lint-go`, `make check-types`, `make check-native`, `make check-mobile`, `make check-blood`, each for what you changed.
- **Never start a full list, nor let a subagent or reviewer start one:** no tests of a whole package, crate or workspace, no wide `-run` pattern, no run of every app scenario, no CI run on a branch, no `scripts/land-gate.sh` beside `land`. Run the named tests that prove your change. `land` runs its gate once, and when it fails, run only the test that failed. The user ordered this on 27 December 2026: full lists had taken 226 hours of two machines in a week, every other landing waited for them, and `main`, the night run and a release run them all anyway. `make test` and the other full lists refuse to start in an agent's session. To measure a step's speed, run that step, not the gate.
- Verify your change on every surface it touches and show the output. When changing rendering, confirm nothing repaints continuously.

## Documentation

- One home per rule; do not repeat rules across `AGENTS.md`, `docs/internal/`, and `.agents/skills/`.
- Edit docs, prompts, and CLI help as one coherent whole following `internal/prompts/content/skills/attn-workflow/references/technical-writing.md`.
- Keep internal docs (`docs/internal/**`, scoped `AGENTS.md`) concise and non-redundant: no onboarding tutorials, click-ops manuals, prose restating code/YAML/allowlists, or probe diaries (raw probe output belongs on the seed).
- Internal reference docs live under `docs/internal/` (testing, native app, instances, DB migrations, harness contract & quirks, performance, VM/Linux runners, Rune fork, Cloud Relay contract, releases).
