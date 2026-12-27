# Two tests know about outside agents now

`main` went red after programs outside attn could drive it. Nothing was wrong
with attn: two tests still expected how it was before. One looked for the old
sentence about other agents in the guidance a session starts with. The other
ran every command in a terminal, but answering an ask is offered only to paired
outside programs, and has no terminal command.
