OpenCode terminals (behind `opencode_terminal_enabled`) now run yolo, delegated and crew work, and answer attn's model calls (titles, the classifier, `attn model call`).

A yolo session gets an allow-everything ruleset on its own conversation, which its subagents inherit. An interactive session on the same server still asks, and nothing is saved at project scope. Model calls run on OpenCode's machine-wide server, which carries no MCP servers: a cold call took 6 s there, against 30 s on a profile's server. Each call uses a temporary conversation that denies every tool and is deleted when the call ends, whether it succeeded, failed, was cancelled or timed out.

A new `harness.Options.ModelEfforts` (plugins: `model_efforts`) marks a harness whose efforts belong to each model. Delegations to such a harness add no default effort when they name no model, and `medium` only when the model's catalog lists it. Every other harness keeps `medium`.

OpenCode still refuses automations, because it has no automatic approval.
