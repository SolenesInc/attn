# Connecting agents outside Attn

Experimental. A program outside Attn, such as Claude Code or Codex started in
your own terminal, can read and drive the agents and the garden of one profile
over MCP. Attn calls such a program an MCP client. It runs on the same machine
as your home and connects to an address that only this machine reaches.

An MCP client can do nearly everything in its profile that your own agents can:
read conversations, message agents, delegate work, change seeds and answer
asks. It sees nothing of your other profiles. Pair only programs you would let
do that.

## Connect a program

1. Turn the endpoint on: Settings → Clients → External MCP, or
   `attn settings set external_mcp_enabled true`.
2. Show the profile you want the program to use in the app, then run
   `attn client pair --name <name>` in a terminal. Attn asks you in the app to
   allow it. Check that both show the same 4-digit code.
3. The command prints a token once. Keep it where other programs cannot read
   it, such as the macOS Keychain.
4. `attn mcp connect claude-code`, `codex` or `openclaw` prints the setup for
   that program. For any other program, `attn client url` prints the address.
   Send the token as `Authorization: Bearer <token>`.

The program gets three tools: `attn_read` runs scripts that only read,
`attn_do` runs scripts that also act, and `skill` lists the commands and their
rules.

## Who agents think is talking

Messages and answers from an MCP client show its name, and agents are told that
it is your agent outside Attn, not you. When the program relays your own words,
it can pass `as_user`. Its message then arrives without a name, as if you had
sent it.

## Disconnect

Settings → Clients lists every paired program with when it was last used.
Revoke stops a program's token at once, also in the middle of a script. In a
terminal, use `attn client ls` and `attn client revoke <name>`. Turning
External MCP off stops all MCP clients and keeps them paired.
