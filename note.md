# Agents that Attnx starts are chats of their own

Attnx has an `agent` tool, and a chat uses it to start helpers. Until now such a helper ran inside the Attnx server, where attn did not show it. With `attnx_server_enabled` on, each one is now an ordinary attn session under the chat that started it. The setting stays off by default, and Settings does not offer it.

```mermaid
sequenceDiagram
  participant M as Chat "main"
  participant S as Attnx server of the profile
  participant A as attn
  M->>S: agent tool, name "Counter"
  S->>A: conversation 18 waits for a session
  A->>A: opens session "Counter" under "main"
  A->>S: bind conversation 18 to that session
  S->>S: the agent begins
  S-->>M: what the agent reports
```

## What happens when something closes

| What happens | What attn does |
|---|---|
| You close an agent | Stops and archives that agent only. Agents that it started go on |
| The agent above writes to a closed agent | Opens its session again with the message, also when attn was away meanwhile |
| You resume a closed agent | It goes on with its chat |
| Attnx is done with an agent for one task (`once: true`) | Closes the session and keeps the chat. It stays open while the chat holds words for the agent, or when attn refuses the close, such as for a seed that only the agent can finish |
| 30 days pass after a close | The chat's log goes, and then the conversation on the server |

An agent on an outpost whose home is away begins as soon as the home is back.

## Also with the setting off

- A closed Attnx chat keeps its log for 30 days, so you can resume it. Before, only the chats of bots kept theirs.
- The command `inject_test_started_conversation` is gone. Tests start real agents instead.

## Defects fixed on the way

- A chat that was being stopped while its profile was deleted waited ten seconds for an answer that could not come.
- An agent that reported in the moment a quiet chat ended its run was cut off.

## Limits

- If attn dies between closing a working agent and telling the server, that agent opens again at the next start.
- Words sent in the very moment Attnx archives an agent for one task are refused, with Retry.

Adapters get one new optional report, `Events::ended`, which only Attnx uses. It is listed in `docs/internal/harness-contract.md`.
