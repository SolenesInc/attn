An edit of a passage in a seed or a doc no longer takes the home down.

`seed_edit` and `doc_edit` with an `old` text that starts or ends in the blank line between two blocks, such as `"## Scope\n"`, crashed the daemon and restarted it under every open agent. Such an edit now applies. A passage edit also leaves the blocks around it alone: they keep their ids, colours and column widths.
