# Pi keeps its brought-back turns when the chat passes through another agent

Fixes b097f99, behind `chat_go_back_enabled` (off by default).

The case: in a Pi chat, go back, click Bring back, switch to Codex, and switch back to Pi before sending anything.

| | Pi's next prompt |
|---|---|
| Before | a new session, with the whole chat retold in front of the words |
| After | Pi's own session with its turns, and only the new words |

`park` in `rust/attn-harness/src/chatlog.rs` dropped the session that the chat had not opened yet. It now keeps it when it opens whole. A session that opens from a place inside it (Claude Code) is parked as before.

Proof: `TestTurnsBroughtBackToPiStayInItsSessionWhenTheChatPassesThroughAnotherAgentUnused` fails without the change and passes with it, and the other go-back and switch tests pass.
