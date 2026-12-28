# Usage and cost

attn counts the tokens each session uses, prices them by model, and shows the total on the session's tile so that you can see what an agent costs while it works. You can set your own price for a model. You can also cap a Claude Code or Codex agent's context window so that the agent compacts its conversation at a number of tokens you choose.

- **People:**
  - The usage badge in a tile's header shows the session's cost, or its tokens when none of the usage has a price. Hovering over the badge previews the breakdown by model. Pressing the badge, or running the palette command "Show <agent>'s usage", pins the breakdown.
  - The palette command "Cap <agent>'s context window" opens the context-window cap dialog for the agent on screen. Once the agent has a cap, the command reads "Change <agent>'s context window cap".
  - `sessions.open` opens the ledger, where the inspector shows the usage of the selected session, whether live or closed.
  - **Settings → Agents and models** holds "Model pricing overrides". On the same page, the Advanced section under Claude Code or Codex holds the default context-window cap for new agents of that harness.
  - **Settings → Background agents** holds "Headless runs", the context-window cap for background tasks.
  - In their own shell, people run `attn session show`, `attn session list --json`, and `attn settings set` with the keys `session_cost.price.<model>`, `session_cost.billed_as.codex-auto-review`, `default_terminal_context_window_cap_<harness>`, and `headless_context_window_cap`.
- **Agents:** agents run the same `attn session` and `attn settings` commands. No command sets the context-window cap of one session.
- **Triggers:**
  - attn reads new usage whenever the agent's own transcript grows, and once more when the agent turn ends. A subagent's usage therefore appears with the next line that the agent itself writes, or when the turn ends.
  - Saving or clearing a session's context-window cap reloads its agent.

## Differs

- **What counts:** a session's usage covers the agent and its native subagents. For Codex, that usage also includes the reviewer that judges approvals, and the breakdown shows that reviewer as "Guardian". Delegates are separate sessions with their own usage. attn's own model calls count toward no session, and **Settings → Costs** shows them ([model-calls.md](model-calls.md)).
- **Sessions and conversations:** usage belongs to the session, not to the conversation. When another session resumes a conversation, attn counts only what that session uses itself. A new conversation that starts inside the agent, such as with `/clear`, opens a new session with no usage.
- **Harnesses:**
  - Claude Code, Codex, OpenCode, and every chat report usage. An agent on a plugin harness reports no usage, so its tile has no usage badge.
  - attn has built-in prices for Anthropic and OpenAI models. When a chat or OpenCode reports its own cost in dollars, attn uses that cost for a model that has no price, and for cache writes of unknown duration even when the model has a price.
  - Most OpenAI models cost more for a request with a prompt of more than 272,000 tokens, and fast mode also costs more. If you set your own price for a model with either higher rate, attn raises your price in the same way.
- **Context-window caps:**
  - Only Claude Code and Codex agents in a terminal take a context-window cap.
  - A session's own cap wins over its harness's default cap. An agent that is already running uses a changed default cap the next time the agent reloads.
  - The cap for background tasks applies to tasks that run on Claude Code and Codex, not to tasks that run on OpenCode. A change to that cap applies to the next task.
- **Profiles:** prices and default caps apply in every profile, while a session's usage stays in its own profile's ledger.
- **Restart:** attn stores usage with the session, so usage survives a daemon restart, a reload, and a session close. A resumed session adds to that stored usage.
- **Outposts:** an agent on an outpost shows its usage on its tile at the home and in `attn session show` like a local agent, at the home's prices.
- **Narrow tile:** when a tile's header runs out of room, attn hides the usage badge before anything else on that line.

## Traps

- The app receives new usage at most once every 30 seconds for each session, so the usage badge, the breakdown, and the ledger's inspector can lag behind a working agent. `attn session show` always shows the current usage. Two cases skip that wait: the first usage after a quiet period reaches the app at once, and attn sends all usage to the app at once whenever any price changes.
- A model's name must match exactly for a price to apply.
- A `*` after a cost means that part of the usage has no price, so the real cost is higher. The breakdown names the reason under the model.
- When attn loses a transcript that it was reading, attn permanently marks that session's usage as incomplete. The usage badge and the usage palette command disappear, although `attn session show` still prints the tokens and the cost, followed by "measurement incomplete".
- The context-window cap dialog says that a blank field means no cap, but a session without its own cap still runs under its harness's default cap. Neither the dialog nor the palette shows that default.
- The mock agent's model has no price, so a mock turn shows tokens and no cost. To see a cost, set a price for `mock-agent-1`, or append a message from a priced model to the mock agent's transcript, as the checks do.
- A mock turn that replies writes its usage in two parts, so the session's usage badge can show only the first part for 30 seconds. A mock turn without a reply writes one part.
- Known fault: the palette also offers the context-window cap command for a Claude Code or Codex chat. Saving the cap then fails with `agent "claude" takes no context-window cap`, or the same for `"codex"`.

## By hand

- **Real usage:** this check needs a Claude Code agent and a Codex agent signed in to test accounts. After a few turns, the tokens and the cost in the usage breakdown match what each harness itself reports for that conversation.
- **Real compaction:** this check needs the same signed-in Claude Code and Codex agents. Set a context-window cap far below the model's own context window, such as 50,000 tokens, and keep working. The harness compacts its conversation once the conversation holds about that many tokens, and the agent continues. The checks prove only that the harness starts with the cap.
