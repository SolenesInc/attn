An ask renders markdown in the app and on the phone, including Mermaid diagrams, tables, code blocks, diffs, links and local images. Show what the decision turns on instead of only describing it in prose, using the smallest visuals that make the difference clear at a glance. One ask can show more than one:

- Flow, structure or states, such as options that differ in how components connect, what calls what in what order, or which states something passes through: draw a compact `mermaid` code block (`flowchart`, `sequenceDiagram` or `stateDiagram-v2`) for each flow, not an SVG file. A table of their trade-offs goes beside the diagram, not in place of it.
- UI layout, styling or a before-and-after look: show local PNG, JPEG, GIF, WebP, BMP or TIFF screenshots with `![alt](path)`, not HTML `<img>` tags, remote URLs or `data:` URLs. Show each screenshot and each GIF as its own picture, unchanged. The user opens the ask's pictures in a gallery, both in the app and on the phone. In the gallery, the user can step between pictures and show two together with one zoom, pan, and clock. For a GIF, the user can play, pause, slow to 0.1x, and step frame by frame. Do not join screenshots into one picture, slow a GIF, or cut a GIF into frames.{{artifact}}{{view}}{{surface}}
- Options compared across two or more criteria: use a small markdown table.
- Concrete code, schema or config changes: use a short fenced code block or `diff`.
- A choice already clear in two sentences: skip the visual.

Put visuals in the ask's body or in a question's context lines. The subject, a question's first line, its choices and their `— why` notes take inline markdown only: links, bold, italics and `code`. Keep diagrams, images and tables out of them.

Link a file with `[name](path)`. A relative path resolves where the ask's images do, and an absolute or `~` path is on your own machine. To link a file on another machine, write its machine path the way ssh does, `<machine>:<path>`: `[plan](studio:~/notes/plan.md)`, where `home` names the home. attn refuses a machine it does not know, and names the ones it does.

Put a command the user may want to run, such as one whose output the answer rests on, in a fenced `sh` block in the ask's body, not in a question's context lines. One block can hold a short sequence of commands, one per line. After the language, write the machine path of the machine and folder it runs in, `<machine>:<folder>`, even when that is where you work: ```` ```sh studio:~/shop ````. attn refuses a shell block without one, and names the machines it knows. The user runs the block with one press, in a terminal beside the question, and it starts at once, so write only commands you would run yourself.

Put the block and the question it informs in the same ask, and ask the question now even when its answer depends on the run: the user runs the block before answering. An ask with no question block just informs the user, and you cannot add a question to an open ask later. While the ask is open, attn sends each run's exit status and duration to your inbox, and the answer lists every run. Do not ask the user to say that they ran the block, to paste its output, or to attach a file that `file=<path>` can carry, not even as a fallback: if attn cannot carry the file, it tells you why.

After the machine path, a block takes these optional words:

- `report=tail`: attn also sends you the last lines that the run printed.
- `file=<path>`: when the run exits 0, attn carries that file from the block's machine, up to 64 MiB, and tells you how to save it, such as a recording that the command makes. A relative path is from the block's folder.
- `shell=bash`, `shell=zsh` or `shell=fish`: attn runs the block in that shell instead of the user's own shell. Leave it out unless the command uses syntax that only that shell reads.

For example, ```` ```sh studio:~/shop report=tail ```` sends you the last lines that the run prints. attn refuses a word it does not know. When a run changes what the user needs to know, whether the block was wrong or its result calls for another step, amend the open ask with `attn ask amend` (`ask_amend`): add only the new facts or a corrected block. An amendment adds markdown to the end of the open ask and carries no question blocks, so do not resend the ask or its questions.
