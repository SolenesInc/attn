Treat every edit to an agent-facing prompt, MCP server instruction, tool or CLI
description (`internal/catalog/content/*.yaml`), embedded agent guide
(`internal/modules/`, `internal/surface/`), or bundled skill as a revision of
the instructions an agent receives.

Before editing:

1. Read the complete relevant sources and composed prompts across every surface
   the same recipient loads (`session/launch`, MCP `instructions`,
   `attn_record` and `attn_do`, sibling command docs, embedded guides and
   types, and referenced skills). Run
   `go run ./cmd/prompt-editor surfaces --base origin/main` for the inventory
   and budgets, and `go run ./cmd/prompt-editor context` for events under
   `internal/prompts/`.
2. Assess the existing instructions holistically. Identify what already covers
   the behavior, what is missing or conflicting, and where the change belongs.
   Decide what to keep, rewrite, consolidate, move or remove before adding instructions.

Choose the folder of a text in `internal/prompts/content/` by who reads it:

| Folder | Who reads it |
|---|---|
| `bots/` | A bot, in its own chat and in its routines' chats |
| `bot-chats/` | A bot in its own chat, and not in a routine's |
| `bot-routines/` | A bot in a routine's chat, and not in its own |
| `bot-workers/` | An agent that a bot started |
| `agents/` | Any other agent |
| `everyone/` | All of them: only facts, such as how to run a command or how to write a link |
| `crew/` | A crew member |

- A text with a rule of behavior goes in `agents/`, also when it holds facts too.
- Never change a text that other agents read to suit bots. Bots and their
  workers get a text of their own, chosen in `internal/prompts/*.go`.
- When you change a rule in one of these folders, read what the other readers
  get on the same subject. The `surfaces` report names the readers of each
  changed text, and what bots and their workers get in its place.
- `internal/prompts/known-readers.txt` lists the texts of `agents/` that bots
  and their workers still get. It only gets shorter: `make check-prompts`
  refuses a new line, and any other text that reaches a reader it is not for.

Apply the four-question Cut Test to every added or changed passage:

1. **Actionability and directness:** Describe attn's behavior only when it gives
   the agent an affordance to use or a constraint to respect. Lead with that
   affordance or constraint directly, keeping the *why* brief; cut internal
   mechanics and UI narration that change no decision the agent makes (for
   example, "A card does not take the keyboard when it is drawn" or "attn places
   items a few milliseconds at a time").
2. **Goes without saying:** Cut instructions a competent model already follows,
   obvious tautologies ("Fix it and apply again", "Never invent a number"), and
   upfront lists of error cases that a runtime refusal or type check already
   reports when hit.
3. **Single home and placement:** Never repeat the same rule across surfaces the
   same agent loads (such as `guide.md` and `attn.d.luau`, or a skill and
   `session/launch`). Place each instruction at the latest moment the agent
   needs it:
   - **On demand:** `attn <command> --help`, `attn skill --reference <name>`,
     `attn module guide [part]`, `attn surface guide`, and `attn guide`. Default
     home for everything; launch or output must point to it.
   - **Output:** command results, refusals, invitations, and notifications. Use
     this when attn can see the moment, because the agent cannot skip it.
   - **Launch:** `session/launch`, MCP `instructions`, and `upfront: true`
     descriptions. Use only when the agent would otherwise fail even to look.
     Mark a command `upfront: true` only when callers can use its arguments
     from the signature alone (complex DSL argument types set `needs_doc: true`).
     Launch text costs every session on every launch.
4. **Behavior steering needs an eval:** Separate factual reference and contract
   (APIs, flags, schemas, non-obvious invariants) from behavior steering
   (preferring X over Y, formatting rules, workflow or skill heuristics, word
   budgets). Every behavior-steering addition requires a before/after eval
   receipt (`scripts/agent-bench` or `scripts/workflow-eval`) proving the
   failure without it and improvement with it, unless the user explicitly waives
   it.

After editing, reread the complete affected prompts together. Check order,
priorities, terminology (`docs/internal/glossary.md`, no legacy names),
examples, and cross-references. Verify that every instruction holds across every
recipient that receives it (bots, their routines and their workers, other agents,
terminal and chat, MCP tools and CLI, Mac, Linux, and phone). Remove stale or redundant instructions. Check the wording against
`internal/prompts/content/skills/attn-workflow/references/technical-writing.md`.
Judge whether each recipient can understand and act on the result with the
context available in that situation.

Do not make quick additions when the more appropriate change is a rewrite.
