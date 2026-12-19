# Notebook

Load this reference when you read or maintain the attn Notebook, your
profile's folder of notes, or write a document with the user. Any agent can
read and write it, and the Chief maintains its structure. The Notebook
outlives any single agent.

The Notebook is a folder of files, mostly markdown. Read, create, and edit files
with your native tools (Read, Edit, Write, `ls`, `rg`). Append a journal entry
with `attn journal append`, which writes through the home. When the user invites
your session to a Collab session on any markdown file (in the Notebook, a local
repository, or an outpost), use the `doc` commands below.

`attn settings get notebook.root.effective` prints the root, and the Chief gets
the root at launch. Each profile sets its folder with `notebook.root`. A blank
value uses `~/attn-notebook`, and a non-default instance adds its name to that
folder name. Profiles on the same folder share its files. attn refuses a
folder inside or around another profile's folder or the default folder. Paths
below are relative to `<root>`.

On an outpost, `notebook.root.effective` is that machine's copy of your
profile's Notebook folder, and the copy syncs with the home. `attn seed show
<seed>` prints the seed's folder on that machine.

`<root>/crew/` holds crew members' homes: a folder per member with the member's
charter and letters. attn records where each home is, so do not move, rename or
delete a home folder by hand. `attn crew move-home` moves one. The Chief can
change what is inside any home.

## Orient first

Before you add anything, load what is already known by reading the index files:

    <root>/index.md             # the bundle guide
    <root>/knowledge/index.md   # the knowledge-base nav

Then browse the relevant subtree with `ls` or `grep` under
`<root>/knowledge/...` or `<root>/journal/`.

## Two layers

- **The journal** is `<root>/journal/<date>.md`: dated entries that form the
  durable, curated log of what was done across attn. It is kept for the user's
  recall and reviews, not as a raw dump. Entries have `type: journal`.
- **The knowledge base** is `<root>/knowledge/`: distilled, timeless notes worth
  keeping, such as decisions, gotchas, and domain knowledge that outlived a
  single change. It is organized **PARA-style**. `projects/` holds bounded
  efforts, roughly one per plot or epic. `areas/` holds ongoing
  responsibilities and subsystems. `resources/` holds reference material.
  `archive/` holds inactive items.

When a `projects/<slug>/` folder corresponds to a plot in the garden, stamp the
`index.md` frontmatter of that folder with `resource: attn:seed/<plot-id>`.
When the work ends, first promote anything durable into `areas/`, because
archived notes drop out of the active view. Then move the folder under
`archive/` yourself.

The knowledge base is not a task tracker. Capture what is *known*, not what is
*to do*.

## Append a journal entry

Append a short prose entry through the home:

```sh
attn journal append --entry 'What changed and why it matters.'
attn journal append --date 2026-06-18 --entry 'An entry for a specific day.'
```

The command creates the day's file with journal frontmatter when needed. Without
`--date`, it uses the home's date. Use the command from outposts too, so concurrent
appends share the same writer. Read the resulting file through your local copy.

## Write a knowledge note

Create a file under the right PARA directory, such as
`<root>/knowledge/areas/notebook.md`, with OKF frontmatter and a tight body:

    ---
    type: note
    title: Notebook is filesystem-canonical
    summary: The .md files on disk are the source of truth.
    sources:
      - /journal/2026-06-18.md
    ---

    The Notebook's markdown files on disk are the source of truth.

## Collaborate on a markdown document

Any markdown document — in the Notebook, a local repository, or an outpost —
supports explicit Collab sessions started by the user with the `+ Collab`
control. `attn doc read` works on any `.md` or `.attndoc` file, and
`attn doc edit` / `attn doc patch` work directly on `.attndoc` files to preserve
untouched blocks and layout safely. For `.md` files, `doc edit`, `doc comment`,
`doc reply`, and `doc threads` refuse with `not_collaborator` until your session
is invited to an active Collab session on that file; use your normal file tools
outside Collab.

While invited to Collab:

- **Propose or apply an edit (`doc_edit` / `attn doc edit`):**

  ```sh
  attn doc edit /path/to/plan.md --old 'The daemon writes the file.' --new 'The daemon writes the file after each change.' --note 'Clarify flush timing.'
  ```

  `--old` must appear exactly once. An empty `--new` deletes the passage. The
  session's edit policy (defaulting from `notebook.agent_edits`:
  `suggest_on_yours`, `suggest_all`, or `apply_all`) decides whether the edit
  applies live with attribution or waits as a suggestion card in the margin
  rail. Pass `--mode suggest` to hold a suggestion card even under `apply_all`,
  and pass `--note` to explain why on the card. Do not repeat a suggested change
  with your file tools: that bypasses what the user chose to review.
- **Open an anchored thread (`doc_comment` / `attn doc comment`):**

  ```sh
  attn doc comment /path/to/plan.md --quote 'retries forever' --text 'Should we cap backoff here?' --kind question
  ```

  Threads live in the daemon and appear in the document's margin rail — never
  written into the markdown file. Omit `--quote` to post an overall document
  note.
- **Reply or resolve (`doc_reply` / `attn doc reply`):**

  ```sh
  attn doc reply /path/to/plan.md --thread t-1234abcd --text 'Capped at 30s above.' --resolve
  ```

- **Read open threads (`doc_threads` / `attn doc threads`):** returns the active
  policy, collaborators, and published threads (pass `--all` to include resolved
  threads; the user's unsent draft messages are never returned).

When the user batches comments or thread replies and hits Send, they arrive in
one "Markdown Annotations" message carrying each `[thread_id]`, its quote, and
the user's text.

## Write a document with the user

When drafting a new post, plan, or letter in the Notebook:

1. Create the note with Write in `<root>/writing-inbox/`, with a short file name
   and `# <title>` as its first line.
2. Run `attn open <root>/writing-inbox/<name>.md` to open it directly editable
   in a unified markdown tile beside your session.
3. In Solo mode the user edits, runs inline `Refine`, and sends batched
   annotations as a "Markdown Annotations" message; when the user starts Collab
   and invites your session, switch to `doc_edit`, `doc_comment`, `doc_reply`,
   and `doc_threads`. Local and outpost markdown files behave the same way.

`writing-inbox/` holds plain markdown: no frontmatter and no `sources:`. When
a document becomes durable knowledge, such as a project's plan, move it into
its folder under `knowledge/` with `mv`, then give it the frontmatter and
`sources:` the rules below ask for. For notes attached to Collab (or carrying
retained Collab marks), the note keeps its marks of who wrote what and an open
editor follows the move.

## Rules that keep the knowledge base trustworthy

- **Grounding is required.** Give every durable knowledge note resolvable
  `sources:` in its frontmatter, as journal anchors or URLs. Do not write a note
  from paraphrase alone.
- **Frontmatter is OKF.** `type:` is the one required field. Its value is an
  open string you choose, such as `note`, not a fixed list. `title`, `summary`,
  `tags`, `created`, `updated`, and `sources` are recommended. attn leaves
  unknown keys untouched. The `index.md` and `log.md` files that attn scaffolds
  have no frontmatter. A project's `index.md` is the exception: it carries
  `resource:`, as above.
- **Links are root-absolute markdown:** `[label](/knowledge/areas/foo.md)`, not
  `[[wikilinks]]`. Keep the relationship kind, such as supersedes or
  relates-to, in prose.
- **Be concise.** Future agents read notes under a token budget, so prefer a
  tight summary plus a `sources:` pointer over a transcript.

## As the Chief

The Notebook holds your member home and the knowledge you maintain. Read
`<root>/index.md` and `<root>/knowledge/index.md` to orient, record durable
decisions in the knowledge base as you make them, and keep the day's journal
current with your view of your profile. Write at the Chief's level of detail:
what moved across your profile's agents, what you delegated, and what you
decided. Do not narrate each agent's work. Each profile has its own Chief.
Chiefs of profiles that share a Notebook folder write to the same files.
