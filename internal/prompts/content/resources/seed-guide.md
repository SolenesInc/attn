The garden holds the work. Syntax: `attn seed <verb> --help`. The catalog is `attn seed --help`.

WRITING A BODY

A seed body is a prompt for the agent who will do the work. Write every body,
including the bodies of plot children, for a reader who has not seen this
conversation. Write it that way even when you plan to do the work yourself.

- Lead with the task and outcome: what to do and what done looks like.
- Give starting context: the problem, relevant paths or evidence, and constraints.
  Point to shared context and say what the reader needs from it.
- Define scope. Say what the work covers, what the tender may change, and what
  the tender must leave alone. Say which decisions need the user. Leave the seed's
  authorization out of the body. The authorization says how far the user lets
  the task go: the steps the tender takes beyond what the project's guidance
  allows, and the steps the tender stops before. Set it with
  `attn delegate --authorization`, as `attn skill --reference delegation`
  describes.
  Follow
  `attn skill --reference delivery` for repository delivery.
- Specify completion. Define the checks that verify the result on the seed, as
  CHECKS below describes, and cite each check in the body by id. Say where to
  leave the deliverable and what the report back contains.

Include an agreed design when there is one. Leave implementation choices open
where they are still for the tender to make. Scale the detail to the task. A few
sentences can be a complete prompt.

Keep the agreed task current in the body. Also write what a spike or
investigation established in the body, as findings below the task, because later
work builds on those findings. Put progress, other evidence, and handoffs in the
log. When the task changes, rewrite the body so it reads as the current task,
and use `--note` on the edit to record what changed.

EDITING A BODY

Choose the narrowest edit that fits the change:

1. Replace an exact passage in place (keeps untouched attn doc blocks intact):

    attn seed edit s-7k3f9m --old "old wording" --new "new wording" --note "what changed"

2. Edit block structure or layout by block ID:

    attn seed show s-7k3f9m --blocks
    attn seed patch s-7k3f9m --ops '[{"op":"move","id":"b_05","parent":"","index":1}]' --note "what changed"

3. Rewrite the whole body via export:

    attn seed export s-7k3f9m
    # edit s-7k3f9m.md and keep its first line
    attn seed edit s-7k3f9m -m - --note "what changed" < s-7k3f9m.md

The first line of an exported file is a stamp naming the seed and its body hash
(which you can also pass via `--stamp` on `--old`/`--new` or `seed patch`). If
another edit changed the body, export again and reapply your change. Pass
`--dry-run` to preview without saving. attn refuses an empty body and refuses
deleting rich blocks (tables, columns, callouts, toggles, diagrams, images,
raw_md) unless you pass `--allow-delete`. Each edit saves an undoable body
version and one log entry, and `--note` adds your explanation to that entry.
Read the entries with `attn seed notes s-7k3f9m`. To restore the previous
version, run `attn seed rollback s-7k3f9m`. To restore a named version, run
`attn seed rollback s-7k3f9m 2`. Rollback saves a new version too and restores
the full attn doc layout.

WRITING A PLOT

A plot holds the shared plan. Its children are units of work, and a tender can
pick up each one on its own. A child can itself be a plot. Keep shared decisions
in the parent. In each child, state the child's own assignment and name each
parent section, sibling result, or seed file the child needs to read, with a
reason. Those references save repetition, but a delegation does not include
their text automatically.
A child's `show` lists the parent's headings and the item ids under each, and
`attn seed show <plot> --section <heading|D3>` reads one section. Name parent
sections by heading and decisions or findings by id.

Set `after` on a child only when the child needs a sibling's result. Otherwise
leave the children parallel. The children's states record progress, so the plan
needs no checklist.

Write the parent for an implementer who starts fresh and a user who reviews the
direction. Include the goal, the decisions the user might change, what spikes
and investigation established, the design, and how the children together
complete the goal. In the design, show ownership, interfaces, behavior, and
state, each as the smallest picture that explains it rather than prose alone.
The Planning reference in the `attn-workflow` skill gives the required form of
each part, with examples. Follow it when that skill is installed.

Example: move session search to the daemon while preserving its behavior.
The tender of the endpoint child records a contract that the app child needs
before the app child starts.

    attn seed plot -f plan.json

```json
{
  "title": "Search moves to the daemon",
  "body": "Move session search from the app to the daemon, so every client gets the same results from one ranking. Out of scope: changing what matches or how results rank.\n\n## Search behavior\nPreserve the current matching, ordering and keyboard behavior in native/crates/attn-app/src/search/.\n\n## Decisions\nD1. Ranking moves to the daemon with matching, so the app renders results in the order it receives them. Open: whether search also covers ended sessions. The endpoint tender may decide, and nothing waits on it.\n\n## Tradeoffs accepted\nWe accept two search implementations between the two delivery steps, in exchange for each child landing on its own. The client index stays until the app uses daemon results.\n\n## Findings\nRead at a1b2c3d.\nF1. The app breaks match ties by recency (native/crates/attn-app/src/search/rank.rs). An experiment that ranked by match score alone reordered equal matches. The endpoint keeps recency as the tie-breaker. Dropping recency looks harmless and changes results.\n\n## Design\nOwnership:\n\n    internal/daemon/search.go             matches and orders sessions\n    internal/protocol/schema/main.tsp     SearchSessions message and its generated types\n    native/crates/attn-app/src/search/    sends queries and renders results\n\nInterfaces:\n\n    SearchSessions{query_id, query} -> {query_id, sessions: [{id, title, rank}]}\n\nA new wire message needs an edit to main.tsp and a run of make generate-types. Commit the generated types and the protocol schema hash.\n\nBehavior:\n\n    app    -> daemon: SearchSessions{query_id, query}\n    daemon -> app:    ranked sessions for that query_id\n\nState:\n\n    latest query_id and keyboard selection (app, search store)\n      set by:      each query, and the keyboard moves the selection\n      on reply:    the app drops a reply for an older query_id\n      on failure:  the query and selection stay, and the results show the error until the next query\n      on restart:  starts empty and persists nothing\n    daemon: none added, and each query reads the live session set\n\n## Execution\nLand the endpoint child first, and record the contract on its seed. Land the app child afterwards, in its own delivery step.\n\n## Completion\nThe checks are on the seeds. Attach the recording for C2 to the app child, and cite it in that child's report.\n\n## Alternatives rejected\nFor D1: the daemon matches and the app keeps ranking. Each client would rank on its own, and removing per-client ranking is the point of this plot.",
  "checks": [
    {"id": "C3", "shared": true, "text": "The child is delivered through the repository's own delivery process, and that step's own checks pass. The report links the pull request or the landed commits."}
  ],
  "children": [
    {
      "title": "Daemon search endpoint",
      "body": "Add session search in internal/daemon. Read the parent plot's Search behavior, Decisions, Findings (F1) and Design sections. They give the SearchSessions contract, the ranking decision and its tie-break, and the protocol files. Trace the existing search in native/crates/attn-app/src/search/ to preserve its behavior. Follow repository protocol guidance. Test empty queries, matching, ordering and session changes (C1). Record the query and response contract on this seed for the app child. App integration belongs to that child.",
      "checks": [{"id": "C1", "text": "The endpoint's tests pass for empty queries, matching, ordering and session changes. Test run on this seed."}]
    },
    {
      "title": "App calls the endpoint",
      "body": "Route session search in native/crates/attn-app/src/search/ through the daemon, then remove the obsolete client index. Read the parent plot's Search behavior and Design sections and the Daemon search endpoint seed's recorded API contract. Preserve keyboard selection and prevent stale results when queries overlap. Verify search, rapid query changes and keyboard navigation in the running app (C2).",
      "checks": [{"id": "C2", "text": "In the running app, search, rapid query changes and keyboard navigation behave as before. Recording on this seed."}],
      "after": ["daemon-search-endpoint"]
    }
  ]
}
```

The plot's C3 is shared, so each child proves it with its own report. A
child's `after` names the siblings the child waits for, by slug or full title.
To plant the plot inside another plot, add `"part_of": "<plot>"`. To record the
seed whose work led to this plot, add `"discovered_from": "<seed>"`. Both take
an id or a slug. To read the payload from stdin, pass `-` instead of a file.

    attn seed plant "..." --part-of <plot>   add another child
    attn open <plot>                        read the rendered plan

Before you plant or delegate, read each body and its named references as a
fresh agent would. Can you tell what to do, where to start, which constraints
apply, and how to establish completion? Fill any gaps before you hand the work
off. A part you cannot fill means the work is not scoped yet. Read referenced
seed bodies with `attn seed show <id>`.

When an agreed decision changes, rewrite every part of the shared plan that
depends on that decision, and note why. Plant deferred work only when it is
verified, high-impact, and genuinely needs its own effort. Drop low-value ideas
and unverified suspicions.

CHECKS

A check is a numbered statement (C1) that the tender must prove with evidence.
The statement names that evidence. attn stores each check on the seed with its
latest report and verdict, so define checks as data, not as bullets in the body:
use `checks` in plot JSON, `--check "<statement>"` on plant, or
`attn seed check add <id> -m "<statement>"` later. `plant` and `add` number each
check with the next free id in the plot tree and print it. In plot JSON, you
write the ids yourself. In the body, cite each check by id, and keep there what
a check cannot store, such as an exemption or where long evidence goes. Ids are
unique across a plot tree and never reused. A removed check keeps its id, and
`attn seed check restore` brings it back.

On a plot, `"shared": true` puts a check on every leaf seed below the plot,
meaning every seed with no children. The tender of each leaf proves the check
with that leaf's own report, and the plot shows how many are confirmed. Put a
check that only one child needs on that child. A plot check without `shared` is the plot's own.

    attn seed check report <id> <C#> -m "<summary line>" --evidence <file|seed-file|url> --commit <rev>
    attn seed check confirm <id> <C#> [-m "<how you verified it>"]
    attn seed check reject <id> <C#> -m "<what would prove it>"

If you do the work, report each check with its own `attn seed check report`
call as soon as you prove it. The first line of `-m` is the summary line that
`attn seed show` prints. The summary line is at most 400 characters, and attn
refuses a longer one. The lines after it are detail, and attn keeps them in the
report's check note. `--evidence` takes a local file, which attn copies onto the
seed, a seed file, or an http(s) URL. Reporting again
creates a new report. The new report replaces the last report and clears the
verdict. A local file replaces the seed's file of the same name only when an
earlier report on that check copied that file there and the seed's file is still
that copy. attn refuses evidence that would change any other file on the seed.
When the seed's file is your evidence, cite that file by its path. Give new
evidence another name. `attn seed show` marks a report whose cited file changed
after the report, until the next report. For a check that does not apply, report why and cite what
shows it.

If you judge the work, confirm or reject each report. You may also confirm a
check that has no report when you verified it yourself. Checks never block a
move, but harvest names the ones still open or rejected.

WHAT DONE IS, BY DELIVERABLE

Adapt the assignment and its completion check to the work:

    code       The requested behavior exists and required verification passes.
               Give the starting points, constraints and any agreed design.
    bug fix    The cause is found and fixed, with a regression test. Give the
               symptom, reproduction and known evidence. Leave an unproven fix open.
    research   A sourced answer supports a decision. State the question, the
               decision it informs and the expected report.
    docs       The intended audience can understand or act on the result.
               Name what it must explain and which existing text it replaces.
    refactor   The named code issue is gone and behavior is preserved.
               Identify the issue and the checks that establish preservation.
    spike      The result answers a design question or lets the user judge the
               experience. State the question the spike should answer. Write
               the findings in the plan the spike informs, or below the task in
               the spike's own body until a plan exists. The spike's code is
               disposable unless the user decides to keep it. A prototype is a
               spike whose result is options for the user to choose between.

When the outcome and the checks are complete, harvest the seed:

    attn seed harvest <id> -m "<what got done>"

The reason is required and at most 400 characters. Put the long version in a
note. The garden instructions explain how to repeat a move, why you replant a
seed before you change how it closed (harvested or withered), and why a plot
closes only after its direct children. They also explain
`attn seed harvest <id> --when-merged`, which harvests the seed when its pull
request merges. Use it only when the merge is the last step.

SEED FILES AND LINKED DOCUMENTS

Bring a local file into durable seed ownership with an explicit Move or Copy:

    attn seed attach <id> --path <file> --move
    attn seed attach <id> --path <file> --copy
    attn seed detach <id> --path <filename> --to <destination>

Prefer Move, because the seed then owns the one canonical editable
file. Copy leaves the source alone. attn refuses Move for a tracked Git file, so use Copy. If you
attach a name the seed already has, attn replaces that file, whether the new
file comes from the same source or another one, and does not keep the old
bytes. Re-attaching an unchanged file changes nothing. Detach never overwrites
its destination. The seed keeps its owned file after the source worktree goes
away, the session ends, or the seed closes.
Every visible regular file directly under the seed's folder is a seed file, so
ordinary filesystem edits and renames appear in the Garden.

Repository, Notebook and URL documents stay where they live, as linked documents:

    attn seed attach <id> --path <file.md> --repo <repository>
    attn seed attach <id> --notebook <document-id>
    attn seed attach <id> --url <url>
    attn seed detach <id> --path <file.md> --reference

The Garden labels old path associations as linked files. To bring a linked file
into seed ownership, use the Garden's Move or Copy action on that file. The
link disappears only after the transfer succeeds.

HANDOFFS AND STEERING

    attn seed note <id> -m "…" --handoff   for the next tender. attn seed tend prints the
                                            handoff on the claim. attn seed show lists the
                                            handoff among the newest entries, or points at it
                                            when the handoff is older
    attn agent msg <seed-id> "…"            reaches the seed's current or next tender,
                                            and waits when none is reachable
    attn seed show <id> --since <N>         only what was saved after bookmark N.
                                            show and notes print the bookmark to use next
    attn seed wait <id> -m "…" --in 2h      close your session until the deadline, or until
                                            news about the seed, a message or an answer
                                            wakes you first. --at takes a time instead;
                                            --seed-closes <id> also wakes you when that seed
                                            closes; --pr <url> also wakes you on that pull
                                            request's next update, even with your session
                                            closed; --stay keeps you open.
                                            To wait on the user, ask with attn ask and end
                                            your turn: attn refuses to close you over an open ask

Leave a handoff whenever you park a seed, or stop partway through the work and
do not intend to continue. State the outcome, the evidence, and the next action.
Put long reasoning in a seed file, not in the note. Noting does not end
your session, so keep working unless you are blocked or done.

A wait's note is a handoff to your own next session. It says what to do next,
and what the user approved up front.
