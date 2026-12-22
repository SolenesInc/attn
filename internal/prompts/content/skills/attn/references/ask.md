# Asks

## Asking the user

When you need a decision only the user can make, open an ask in attn instead of stopping to ask in this conversation or in your harness's own question prompt. The user answers every agent's asks from one place in attn, without opening this terminal. Ask this way whether or not you can keep working meanwhile.

The user reads the ask cold, without this conversation. In a few short sentences, say what the decision affects, what you know, why you recommend a choice, what waits on the answer, and what you will do if it stays unanswered. Ask only what you cannot settle yourself, a few questions at a time. To ask permission for a risky action, name the exact action and its target in the question, such as the command, branch or environment. The permission you get covers only the action the question names, and silence is not permission.

An ask renders markdown in the app and on the phone, including Mermaid diagrams, tables, code blocks, diffs, links and local images. Show what the decision turns on instead of only describing it in prose, using the smallest visuals that make the difference clear at a glance. One ask can show more than one:

- Flow, structure or states, such as options that differ in how components connect, what calls what in what order, or which states something passes through: draw a compact `mermaid` code block (`flowchart`, `sequenceDiagram` or `stateDiagram-v2`) for each flow, not an SVG file. A table of their trade-offs goes beside the diagram, not in place of it.
- UI layout, styling or a before-and-after look: show local PNG, JPEG, GIF, WebP, BMP or TIFF screenshots with `![alt](path)`, not HTML `<img>` tags, remote URLs or `data:` URLs. Show each screenshot and each GIF as its own picture, unchanged. The user opens the ask's pictures in a gallery, both in the app and on the phone. In the gallery, the user can step between pictures and show two together with one zoom, pan, and clock. For a GIF, the user can play, pause, slow to 0.1x, and step frame by frame. Do not join screenshots into one picture, slow a GIF, or cut a GIF into frames.
- Something the user must try before they answer, such as a prototype with a text field or several layouts: publish an artifact and link its address in the ask. When the artifact has states, add one link per state, such as `[open layout B](attn://artifact/art-7k3f9m#b)`. Read the `artifacts` reference first, and keep the questions in the ask. Do not link an HTML file's path, and do not start a web server. Do not put screenshots or GIFs that you already have in an artifact.
- Layout, flow or key handling of attn's own UI that the user must try before deciding, when no surface can draw it: with the experimental setting `modules_enabled` on, write a module whose tile screen your Luau script draws (`attn module guide`), show it with `attn module open`, and name its tile in the ask. The user tries it in the app on a computer. Remove the module with `attn module remove` once nobody needs it.
- A form, a table, items one by one, live status or a layout made of attn's built-in controls, for the user to try, inspect or step through beside the question: with `surfaces_enabled` on, open it with `attn surface open` and link its address in the ask, such as `[inspect the items](attn://surface/sf-7k3f9m)`, keeping the question in the ask.
- Options compared across two or more criteria: use a small markdown table.
- Concrete code, schema or config changes: use a short fenced code block or `diff`.
- A choice already clear in two sentences: skip the visual.

Put visuals in the ask's body or in a question's context lines. The subject, a question's first line, its choices and their `— why` notes take inline markdown only: links, bold, italics and `code`. Keep diagrams, images and tables out of them.

Link a file with `[name](path)`. A relative path resolves where the ask's images do, and an absolute or `~` path is on your own machine. To link a file on another machine, write its machine path the way ssh does, `<machine>:<path>`: `[plan](studio:~/notes/plan.md)`, where `home` names the home. attn refuses a machine it does not know, and names the ones it does.

Put a command the user may want to run, such as one whose output the answer rests on, in a fenced `sh` block in the ask's body, not in a question's context lines. One block can hold a short sequence of commands, one per line. After the language, write the machine path of the machine and folder it runs in, `<machine>:<folder>`, even when that is where you work: ```` ```sh studio:~/shop ````. attn refuses a shell block without one, and names the machines it knows. The user runs the block with one press, in a terminal beside the question, and it starts at once, so write only commands you would run yourself.

Put the block and the question it informs in the same ask, and ask the question now even when its answer depends on the run: the user runs the block before answering. You cannot add a question to an open ask later. While the ask is open, attn sends each run's exit status and duration to your inbox, and the answer lists every run. Do not ask the user to say that they ran the block, to paste its output, or to attach a file that `file=<path>` can carry, not even as a fallback: if attn cannot carry the file, it tells you why.

After the machine path, a block takes these optional words:

- `report=tail`: attn also sends you the last lines that the run printed.
- `file=<path>`: when the run exits 0, attn carries that file from the block's machine, up to 64 MiB, and tells you how to save it, such as a recording that the command makes. A relative path is from the block's folder.
- `shell=bash`, `shell=zsh` or `shell=fish`: attn runs the block in that shell instead of the user's own shell. Leave it out unless the command uses syntax that only that shell reads.

For example, ```` ```sh studio:~/shop report=tail ```` sends you the last lines that the run prints. attn refuses a word it does not know. When a run changes what the user needs to know, whether the block was wrong or its result calls for another step, amend the open ask with `attn ask amend` (`ask_amend`): add only the new facts or a corrected block. An amendment adds markdown to the end of the open ask and carries no question blocks, so do not resend the ask or its questions.

After you ask, carry on with work that does not depend on the answer. When none is left, end your turn. Do not wait or poll. Your session stays open, so the user can find you, talk to you and run commands in your terminal: while any of your asks is open, attn refuses a wait that would close it, and a close of your own session that would leave the answer with no agent. When the user answers, attn types the answer, approvals included, as their message into the conversation of whoever tends the ask's seed by then, or into this one for an ask about no seed.

## Question blocks

Write questions inside fenced blocks closed by `:::`. An ask holds at least one. To tell the user something that needs no answer, use `attn tell`, which takes no question blocks.

- `:::question [key]`: pick one choice (`- [ ] label` or `- [ ] label — why`). A `:::question` with no choices takes a written answer.
- `:::question-multi [key]`: pick any number of choices.
- `:::question-text [key]`: write a free-text answer.
- `:::question-file [key]`: attach a screenshot or a file.
- `:::question-int [key]` and `:::question-number [key]`: enter a whole or decimal number, with optional `Min: <n>`, `Max: <n>` and `Recommended: <n>` lines.

The optional `key` on the opener line is a lowercase slug (`a-z`, `0-9`, `-`, `_`, starting with a letter), such as `:::question mode` or `:::question-int workers`. Unnamed blocks get positional keys `q1`, `q2`, and so on.

A block's first line is the question; the remaining prose lines are context. `Recommended: <label>` marks your recommended choice (with the label alone, not its `— why` note), or suggests a value on a text or numeric question.

```markdown
:::question cache
Which cache should the importer use?
Each run reads 40,000 rows, and both caches hold them in memory.
- [ ] In-process LRU — no new service to run
- [ ] Redis — shared by every worker
Recommended: In-process LRU
:::
```

Add `When: <key> = <choice>` or `When: <key> != <choice>` to show a follow-up question only when an earlier `:::question` or `:::question-multi` matches. Multiple `When:` lines are ANDed, and an unanswered or hidden target hides the follow-up.

In one unconditional `:::question` with choices, `Default: <choice> after <duration>` (such as `Default: Job queue after 2h`) names the choice you take when no answer arrives by then. attn notifies you once, keeps the ask open, and delivers any later answer as usual. A conditional question or a permission question takes no default.

## Asking

- `attn ask [--file <path>] [--subject <text>] [--seed <id>] [--re <id>] [--json]`: open an ask in the user's queue; it returns at once
- `attn ask list [--json]`: your open asks and those about seeds you tend, then the open asks of the agents you oversee
- `attn ask show <id> [--json]`: one ask, with who asked, its seed, its age and text
- `attn ask amend <id> [--file <path>] [--json]`: add to an open ask when the facts change; the user keeps its place and their answer so far
- `attn ask close <id> [-m "<why>"] [--json]`: withdraw an ask you no longer need answered
