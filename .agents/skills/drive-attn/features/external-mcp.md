# External MCP

External MCP lets a program outside attn, such as Claude Code or Codex in your own terminal, work in one profile as an MCP client. After you pair the program with the profile, the program reads and drives that profile's sessions and garden over HTTP on the same computer. The experimental setting `external_mcp_enabled` turns External MCP on and is off by default.

- **People:**
  - **Settings → Clients** ([settings.md](settings.md)) holds the `external_mcp_enabled` switch and shows the endpoint's address with a button that copies the address. The page also lists the active profile's MCP clients beside its paired senders ([quick-capture.md](quick-capture.md)) and lets you revoke one or all of them.
  - When a program asks to pair, a dialog in the app shows the program's name, the profile, and a code. You compare that code with the code the program shows, then press Deny or Allow.
  - In your own shell, run `attn client` to pair, list, and revoke clients, or to print the endpoint's address. Run `attn mcp connect` to print setup steps for Claude Code, Codex, or OpenClaw.
  - A client's message appears in the agent's conversation with the client's name. If an ask follows one that a client answered, the later ask says that the client answered.
- **MCP clients:** a paired MCP client calls the tools `attn_read`, `attn_do`, and `skill` at `POST /v1/mcp`, with its token as a bearer token. The tool `skill` lists every command that a client's script can call.
- **Agents:** an agent reads which client sent a message, answered its ask, wrote a note on a seed, or set the authorization the agent works under. An agent cannot pair a client, because attn refuses `attn client pair` inside a session.
- **Triggers:** None.

## Differs

- **attn's own MCP tools:** an agent in a session has tools with some of the same names ([agent-tools.md](agent-tools.md)), but an MCP client's script commands differ. Because an MCP client has no session of its own, commands that need a session, such as `terminal_run`, do not exist in client scripts. In contrast, only an MCP client has the `ask_answer` that answers any open ask in the profile. A bot's tool of the same name answers the questions of the bot's own workers.
- **Messages and answers:** a client's ordinary message reaches the agent through the inbox ([inbox.md](inbox.md)) and says that the client is the user's agent. With `as_user`, the message arrives as the user's own words, and nothing in the message names the client. On `ask_answer`, `as_user` hides who answered ([asks.md](asks.md)).
- **Paired senders:** a paired sender and an MCP client each have a token, and neither token works in place of the other. Because **Settings → Clients** lists both kinds, **Revoke all** on that page also revokes every paired sender of the active profile. To revoke only MCP clients, run `attn client revoke --all --kind mcp`.
- **Profiles:** a client belongs to the profile the app showed when you pressed Allow, and deleting that profile ends the client's token. In a shell outside attn, `attn client ls` and `attn client revoke` need `--profile` when more than one profile exists.
- **Turning the setting off:** when `external_mcp_enabled` is off, the endpoint answers no client, and any running script stops before its next command. The pairings stay, so the same tokens work again once the setting is on again.
- **Revoked clients:** after a client is revoked, the seeds, notes, and answers that the client wrote keep its name.
- **Outposts:** only the home serves the external MCP endpoint, and only to programs on the home's own computer. A client still reaches agents on an outpost through the home. In an app on another computer, **Settings → Clients** shows a note in place of the endpoint's address.

## Traps

- Only the app can allow a client, so pairing needs a running app. `attn client pair` waits until you decide, and stopping the command withdraws the request.
- `attn client pair` prints the token once, on the last line of its output. Keep that output out of any proof you attach.
- Escape and a click outside the pairing dialog do not close it.
- Revoke and **Revoke all** act on the first press without asking for confirmation.
- A client's last-used time updates at most once a minute, and **Settings → Clients** reads that time when the page opens. To see a newer time, switch to another section and back.
- A client script stops after 1,000 commands.
- `session_wait` in a script waits at most 20 seconds. It returns at once for an agent that is closed, has an open ask, waits for input, needs approval, or is idle. With `wait_past`, it returns at once when the agent's state differs from the state that you name.

## By hand

- **A real MCP client:** this check needs the real `claude` program, but no account, because listing the servers calls no model. Set `CLAUDE_CONFIG_DIR` and `ANTHROPIC_CONFIG_DIR` to separate empty folders for `claude`, and follow the steps that `attn mcp connect claude-code` prints. `claude mcp list` then reports attn as connected.
- **Turning the setting off during a running script:** pair a client and start an `attn_do` script that writes a note on a seed, waits for a working agent with `session_wait`, and then writes a second note. Turn `external_mcp_enabled` off during the wait. The seed gets only the first note.
- **An outpost:** this check needs an outpost set up as [outposts.md](outposts.md) describes. On the outpost, `attn client url` and `attn mcp connect codex` refuse and point to the home. An app connected from another computer shows `settings.mcp.remote-note` in place of `settings.mcp.url`.
- **The phone:** this check needs a paired phone ([phones.md](phones.md)). Answer an agent's ask from an MCP client, then have the agent open a second ask with `--re` and the first ask's id. On the phone, the second ask says that the client answered the first ask.
