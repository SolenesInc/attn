Put a command the user may want to run, such as one whose output the answer rests on, in a fenced `sh` block in the ask's body, not in a question's context lines. One block can hold a short sequence of commands, one per line. After the language, write the machine path of the machine and folder it runs in, `<machine>:<folder>`, even when that is where you work: ```` ```sh studio:~/shop ````. attn refuses a shell block without one, and names the machines it knows. The user runs the block with one press, in a terminal beside the question, and it starts at once, so write only commands you would run yourself.

Put the block and the question it informs in the same ask, and ask the question now even when its answer depends on the run: the user runs the block before answering. You cannot add a question to an open ask later. While the ask is open, attn sends each run's exit status and duration to your inbox, and the answer lists every run. Do not ask the user to say that they ran the block, to paste its output, or to attach a file that `file=<path>` can carry, not even as a fallback: if attn cannot carry the file, it tells you why.

After the machine path, a block takes these optional words:

- `report=tail`: attn also sends you the last lines that the run printed.
- `file=<path>`: when the run exits 0, attn carries that file from the block's machine, up to 64 MiB, and tells you how to save it, such as a recording that the command makes. A relative path is from the block's folder.
- `shell=bash`, `shell=zsh` or `shell=fish`: attn runs the block in that shell instead of the user's own shell. Leave it out unless the command uses syntax that only that shell reads.

For example, ```` ```sh studio:~/shop report=tail ```` sends you the last lines that the run prints. attn refuses a word it does not know. When a run changes what the user needs to know, whether the block was wrong or its result calls for another step, amend the open ask with `attn ask amend` (`ask_amend`): add only the new facts or a corrected block. An amendment adds markdown to the end of the open ask and carries no question blocks, so do not resend the ask or its questions.
