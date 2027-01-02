An attn delegation is a separate agent session that the user can inspect and steer. Start a delegation when the user or the assigned task authorizes it. A configured role does not authorize a delegation, and neither does the seed you were assigned. Before delegating, {{read_reference}}.

By default, use the roles and models that attn is configured with. If the user explicitly asks for a different role or model for a delegation, use that role or model for that delegation only, and leave the saved settings unchanged.

If standing guidance in AGENTS.md, skills, or other instruction files conflicts with the attn configuration, explain the specific conflict and ask the user which should govern.

An agent that you start with your harness's own tool, such as a subagent, is not a delegation. It works in your folder and reports to you.
