# External MCP

A program outside attn pairs with one profile as an MCP client and drives the
profile's sessions and garden over HTTP on loopback. The setting
`external_mcp_enabled` turns it on, and it is off by default.

## Sub-features

- `external-mcp-endpoint`: `/v1/mcp` serves `attn_read`, `attn_do` and `skill` to a live token of kind `mcp`, from loopback only and without an `Origin` header.
- `external-mcp-pairing`: the user allows a program in the app, and the program gets its token once.
- `external-mcp-isolation`: a client acts within its one profile. What belongs to another profile answers like something that does not exist.
- `external-mcp-revoke`: a revoked token is refused at once, also between two commands of a running script. Turning the setting off does the same and keeps the pairings.
- `external-mcp-names`: messages, ask answers and records name the client. With `as_user` a message or an answer arrives without a name.

## How to get to it

### People

- **Settings → Clients** (`native/crates/attn-app/src/settings/senders.rs`): the switch External MCP (`settings.flag.external_mcp_enabled`), the endpoint's address (`settings.mcp.url`, Copy `settings.mcp.copy`), and the clients with Revoke and Revoke all (`settings.senders.revoke-all`).
- Approval dialog (`sender-pairing-dialog`, `native/crates/attn-app/src/sender_pairing.rs`): `Allow MCP client “<name>”?` with the profile and the 4-digit code.
- Their own shell (`cli/attn/src/commands/client.rs`, `cli/attn/src/commands/mcp.rs`):
  - `attn client pair --name <name> [--json]`, refused inside an attn session
  - `attn client ls [--profile <name|id>] [--kind <sender|mcp>] [--json]`
  - `attn client revoke <id|name>` or `--all`, with the same flags
  - `attn client url [--json]`, refused on an outpost
  - `attn mcp connect <claude-code|codex|openclaw>`

### Programs

- `POST /v1/mcp` with `Authorization: Bearer <token>` (`rust/attnd/agents/src/external_mcp.rs`). The commands a script may call are those with `external: true` in `internal/catalog/content/*.yaml`.

### Agents

- An agent reads who wrote to it in the message and in its inbox (`internal/prompts/content/session/peer-sender-client.md`, `internal/prompts/content/ask/answer-from-client.md`), and who answered an ask when it looks the ask up with `ask show` (`internal/prompts/content/ask/answered-by.md`).


## Driving it

Preconditions:

- Use the baseline instance with its app, launched as [../SKILL.md](../SKILL.md) says. Only the app can allow a pairing.
- Make a proof folder with `P=$(mktemp -d /tmp/drive-attn-external-mcp.XXXX) && echo "export P=$P" >> $DRIVE_ENV`. The pairing output holds a live token, so keep it out of the proof you attach.
- Make a second profile, Other, as [profiles.md](profiles.md) describes, and plant one seed in each profile: `./attn seed plant "<title>" --profile <name>`.
- Save this in the env file, to call the endpoint with the token in `$TOK`:

```sh
mcp() { curl -s -X POST "$(./attn client url 2>/dev/null)" -H "Authorization: Bearer $TOK" -H 'Content-Type: application/json' -H 'Accept: application/json, text/event-stream' -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"$1\",\"params\":${2:-{\}}}" -w '\n%{http_code}\n'; }
```

- **Off by default.** Call `mcp tools/list` before turning the setting on: 404, `external MCP is disabled`. Run `./attn settings set external_mcp_enabled true`.
- **Pair.** Run `./attn client pair --name Dots --json > $P/pair.out &`. `bridge wait '{"target":{"key":"sender-pairing-dialog"}}'` returns the dialog `Allow MCP client “Dots”?`, and `sender-pairing.match.code` names the `code` on the first line of `$P/pair.out`. Press `sender-pairing.allow`: the second line carries the `token`. Pair again and press `sender-pairing.deny`: the command fails with `the user denied pairing "<name>"`.
- **Read and act.** `mcp tools/list` names `attn_read`, `attn_do` and `skill`. Through `tools/call`, run `return seed_ls({flat:true})` in `attn_read`: only the paired profile's seed is there. `seed_note` is refused in `attn_read` and works in `attn_do`, and `./attn seed show <id>` names Dots as the note's author.
- **The other profile.** `seed_show` of Other's seed answers as it does for an id that does not exist, and `seed_search` for its title finds nothing.
- **Refused at the door.** A wrong token gets 401. A right token with an `Origin` header, or with a foreign `Host`, gets 403.
- **Names.** Add an agent with `wsctl add-session --cwd <folder> --agent claude --label Robin --id <uuid>`, and send it `agent_msg` twice from `attn_do`, once with `as_user: true`. `./attn agent inbox --session <uuid>` shows the first from Dots and the second without a name.
- **Who answered.** Have Robin open an ask, and answer it from `attn_do` with `ask_answer({ask, note})`. `./attn ask show <ask> --session <uuid>` starts the answer with `Answered by Dots`. An ask opened with `--re <ask>` shows `Dots answered` in its `asks.follows` line, in the app and on the phone. With `as_user: true` neither names Dots.
- **A real MCP client.** `./attn mcp connect claude-code` prints the setup steps. Follow them with a scratch `CLAUDE_CONFIG_DIR`: `claude mcp list` reports attn as connected.
- **Settings.** Open Settings and press `settings.nav.senders`: `settings.mcp.url` shows the address `./attn client url` prints, and `settings.senders.list` lists Dots as an MCP client.
- **Revoke under a running script.** Start an `attn_read` script that loops over `seed_ls`, and run `./attn client revoke Dots`: the script stops with `not_allowed`, and the next call gets 401. Pair again and press `settings.senders.revoke-all`: `settings.senders.empty` appears and the call gets 401.
- **Off, then on.** With a client paired, turn the setting off: 404. Turn it on: the same token works.
- **Delete the profile.** Pair a client with Other, message a session there, and delete Other: its token gets 401.

## Contexts

- **Outposts**: only the home serves the endpoint. On an outpost, `attn client url` refuses and Settings shows `settings.mcp.remote-note` in place of the address.
- **Profiles**: a client belongs to the profile the app showed when the user allowed it. If the app's profile changes while the dialog is open, the approval is refused and the dialog names the new profile.
- **Harnesses**: the commands that work only inside a running session, such as the launch tools, are not offered to a client.

## Tests

- Wire: `internal/daemon/external_mcp_wire_test.go`, `internal/daemon/senders_wire_test.go`, `internal/daemon/garden_authorization_wire_test.go`, `native/crates/attn-app/tests/wire/sender_pairing.rs`, `native/crates/attn-app/tests/wire/settings/senders.rs`.
- Stack: `cmd/attnd/session_wait_stack_test.go`, `cmd/attnd/send_stack_test.go`.

## Gotchas

- Revoke and Revoke all act on the first press, without a question.
- Settings → Clients lists clients of the active profile only. `attn client ls --profile <name>` reads another's.
- A script stops at 1,000 commands. Keep the revoke check's script to reads, with few enough that the revoke comes first.
