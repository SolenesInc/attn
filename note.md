A `seed show --section` read no longer marks the caller's unread seed update as read.

Before, every command that looked a seed up marked the update read, so an agent that read one section of a body, or asked for a section the body lacks, lost the ringing note without it ever being shown. Since b0c715032 that reached agents' tool calls too. Now only the reads that show the log mark the update read: a whole or `--since` `seed show`, and `seed notes`.

Trade-off: `seed export` and `send-to-chief` also stop marking the update read, because they show no log either.

Checked on a non-production instance through the real CLI: a section read, a refused section and an export left the ringing note in the inbox; a whole show cleared it.
