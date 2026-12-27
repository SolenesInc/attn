# Go back to an OpenCode `/compact` with words after it

Behind `chat_go_back_enabled`, which stays off by default.

OpenCode compacts on `/compact keep the fruits` and stores that message as a `compaction`, not as a prompt. Going back to it copied the session with the compaction still in it, so the agent had only the summary. attn now cuts before the compaction, and the agent has the turns whole.

| | Agent remembers after going back to `/compact keep the fruits` |
|---|---|
| Before | first, its answer, the compaction |
| After | first, its answer |

Proof: `TestAnOpenCodeChatThatGoesBackToACompactionHasItsTurnsWhole` fails without the change and passes with it. OpenCode 2.4.5 itself made the copy before a compaction in a live probe.
