Agents can now edit a Notebook note through attn: `attn notebook edit <note> --old <text> --new <text>`, or the `notebook_edit` tool. The edit is written as the agent's session and, per the new home setting `notebook.agent_edits` (Settings → Files and locations → Agent edits to your notes), either applies or waits as a suggestion the user accepts in the note. By default an edit that touches the user's own text waits; the rest applies.

An applied edit, like `attn journal append` on an open journal, is in the file when the command answers, so the agent's next read sees it.
