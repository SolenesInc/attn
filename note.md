Give prefixed names in `docs/internal/glossary.md` to every meaning of "turn" and "run" and to the four other bare words defined more than once, as approved by the user in ask `a-wgzfya` (seed `s-7ycj6h`, under `s-5j4ja0`).

## Changes

- **Six prefixed turn/run names + 16 referencing lines** (matching `seeds/s-5j4ja0/turn-run-lines-to-approve.md` word for word): `attention turn`, `agent run` with child `agent turn (1..n)`, `automation run`, `text run`, and `module command run` (with `command outcome (1)` attached under it). No lines added to `Legacy names`.
- **Short-words note:** Added the approved sentence after the first sentence of the glossary noting when the last word of a name may stand alone in text or on a screen.
- **Four duplicated glossary words** (entry names only, definitions unchanged): `desktop row` / `timeline row`, `agent state` / `seed state` / `bridge state`, `supervisor verdict` / `check verdict`, and `session close` / `member close`.

## Verification

- `./scripts/check-agent-docs` exited 0 on the rebased diff.
- Compared `git diff origin/main...HEAD -- docs/internal/glossary.md` word for word against `seeds/s-5j4ja0/turn-run-lines-to-approve.md` and the four approved renames.
- No code, prompts, settings, or UI files were edited.
