# Notebook

Load this reference when you read or maintain the attn Notebook, your
profile's folder of notes, or write a document with the user. Any agent can
read and write it, and the Chief maintains its structure. The Notebook
outlives any single agent.

The Notebook is a folder of files, mostly markdown. Read the files with your
native tools (Read, `ls`, `rg`), and create a note with Write. Edit a note
that exists with `attn notebook edit`, so the edit is yours and follows the
user's choice. Append a journal entry with `attn journal append`. Both
commands write through the home.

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

## Edit a note

Read the note, then replace one passage of it, as your Edit tool does:

```sh
attn notebook edit <root>/knowledge/areas/notebook.md --old 'The daemon writes the file.' --new 'The daemon writes the file after each change.'
```

`--old` must appear exactly once in the note. When it appears nowhere or more
than once, nothing changes and the refusal says which. Copy it from the note
again, or include more of the text around it. An empty `--new` deletes the
passage.

The user may have the note open and be typing in it. attn applies your edit
beside their typing and marks it as yours until they review it. The user's
`notebook.agent_edits` setting decides whether your edit applies or waits as a
suggestion:

- `suggest_on_yours`, the default, holds an edit that changes text the user
  wrote and applies the rest.
- `suggest_all` holds every edit.
- `apply_all` applies every edit.

The command says whether it applied or suggested your edit. An applied edit is
in the file when the command answers, so your next Read sees it. A suggestion
leaves the file as it was until the user accepts it in the note. Do not make
the same change with your file tools: that applies what the user chose to
review.

An edit with your file tools still lands, but it applies at once and is marked
as yours only when your harness reports the write. `attn notebook edit` takes
a path in the home's Notebook folder, so on an outpost, edit your copy with
your file tools.

## Write a document with the user

When the user wants to write or shape a document with you, such as a post, a
plan or a letter, write it in the Notebook so you both work in one file:

1. Create the note with Write in `<root>/writing-inbox/`, with a short
   file name and `# <title>` as its first line.
2. Run `attn open <root>/writing-inbox/<name>.md --edit`. On the home, the note
   opens as a live co-written document in Edit mode in a markdown tile beside
   your session, bound to your session. On an outpost, it also opens in Edit
   mode and saves to your copy with conflict checks, without live merging.
   Without `--edit`, `attn open` opens in Read mode for reading and annotating.
   The user can switch between Read and Edit at any time.
3. On the home, propose each change with `attn notebook edit`, as above, so the
   user sees it as yours. On an outpost, edit your copy with your file tools.

The user types in the note while you work, and may start the note from the
launcher instead. Comments the user leaves in Edit or Read mode queue into the
note's annotation draft and reach you together when sent as a "Markdown
Annotations" message with the note's path, each quoted passage, and the user's
notes.

`writing-inbox/` holds plain markdown: no frontmatter and no `sources:`. When
a document becomes durable knowledge, such as a project's plan, move it into
its folder under `knowledge/` with `mv`, then give it the frontmatter and
`sources:` the rules below ask for. The note keeps its marks of who wrote
what, and an open editor follows the move.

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
