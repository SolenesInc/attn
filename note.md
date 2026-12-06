# The scenario harness's mock Claude speaks the Claude Code mod

Repairs `native-crew-management`, red on main since 0d588a988 made Claude's
input wait for its mod. The mock agent that scenarios and `drive-attn` launch as
`claude` only read its terminal, so a ring to it waited forever. It now plays
the mod's side of the protocol, as the daemon test worlds' fake mod does: it
polls the daemon, holds what arrives during a turn, and submits it as the next
prompt when the turn ends.

For maintainers: a mock Claude's ring arrives through the mod at once, so it
no longer waits out the 30 seconds after typing. `drive-attn`'s inbox and
agent-launch recipes say what changed.
