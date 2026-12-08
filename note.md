# A chat over ACP reads as any conversation

Behind `chat_agents_enabled` (off by default), a Claude chat run through
`claude-agent-acp` now answers everything attn reads about a conversation,
from its chat log:

- `attn session transcript` pages it with a cursor of its own. An entry shows
  only once it can no longer change, so each event is read once. A call that
  its dead agent never returned stops holding the page once its run ended.
- `attn agent peek`, the message window and the activity line read it too.
- The session's cost grows by what each run added. Claude's `usage_update.cost`
  is the session's cost so far, across turns and resumes, so a run costs its
  end's cost minus the last one counted. A cancelled run's cost carries to the
  next run.
- A call that edits a markdown file shows in recent files, and a command that
  opens a pull request records it.

No live agent turns ran for this change. The wire tests drive the fake
`claude-agent-acp`.
