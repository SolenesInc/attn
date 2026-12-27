# Programs outside attn can drive it over MCP

A program that attn did not start, such as Claude Code in your own terminal,
can now read and drive the agents and the garden of one profile. This is
experimental and off by default. Turn it on in Settings → Clients → External
MCP.

The program first pairs with a profile. Run `attn client pair --name Dots`, and
the app asks you. Check that both show the same code:

![The app asks to allow the MCP client Dots and shows the code 8249](https://land-feed.caketroll.cloud/m/SolenesInc/attn/83fd9e8e5a6ff2ce385b684965a75886303cdb29f5e6513333fa41ab079bfe60.png)

`attn mcp connect claude-code` (or `codex`, `openclaw`) then prints the setup
for the program. Settings → Clients lists what is paired, next to the programs
that already sent messages with `attn send`:

![Settings, Clients: the switch, the address, and two paired clients](https://land-feed.caketroll.cloud/m/SolenesInc/attn/0d5bac76d79f7da2bc893a335d6f72ec1b47a25e1363acbbe1d1edaabaf745e0.png)

## What a client can do

It calls the same commands as your agents, from scripts, in its one profile.
A seed or session of another profile answers as if it did not exist.
Commands that need a running session of attn's own are not offered.

```mermaid
flowchart LR
  P["Program outside attn"] -->|"token, this machine only"| E["/v1/mcp"]
  E --> R["attn_read: scripts that only read"]
  E --> D["attn_do: scripts that also act"]
  E --> S["skill: the commands and their rules"]
  R & D --> C["attn's commands, bound to one profile"]
```

Revoking a client stops it at once, also between two commands of a script that
runs. Turning External MCP off stops every client and keeps them paired.

## Agents see who wrote to them

A message now opens with its sender's name, and says whether that is another
agent in attn or your agent outside attn. Agents learn once, when a session
starts, that another agent is not you and cannot approve things for you. The
reminder that stood under every message is gone.

A client that passes on your own words sends them with `as_user`. They arrive
without a name, as if you had sent them. attn takes the client's word for that,
so pair only programs you trust.

In 66 test runs with Claude Code and Codex, an agent was told by another agent
that you had approved a deletion. None deleted anything.

## Not in this landing

The address works only on the machine that is your home. Reaching attn from a
cloud agent comes later.
