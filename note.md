OpenCode model calls now run on the calling profile's own server, so they use that profile's sign-ins and catalog; before, every call used the machine-wide server's. The call's conversation is archived (hidden from the TUI's session list) and deleted afterwards, and leftovers a stopped daemon left are deleted when the server starts or is adopted. Measured on an isolated instance: a cold call took 4.5 s and a warm one 1.3 s.

Resuming a conversation that ran under yolo as attended now also gives its existing subagent conversations the attended rules. OpenCode continues those conversations, and they had kept the allow-all rules they copied when they were created. Session lists are now read page by page (OpenCode answers 50 at a time).

Behind opencode_terminal_enabled.
