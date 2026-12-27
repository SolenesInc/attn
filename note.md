# Codex, OpenCode and Pi chats can go back too

In a chat, you can return to a message you sent earlier, change it, and go on from there. Until now only Claude Code chats could. Codex, OpenCode and Pi chats can now do it as well. It is still behind the experimental setting `chat_go_back_enabled`, which is off by default.

The agent goes on in its own session, with the later turns cut off. attn never tells it the conversation again, so what stays is read from the prompt cache instead of being paid for in full. Each agent offers a different way to cut:

```mermaid
flowchart LR
  back["You go back to message 3"] --> codex["Codex cuts its session at a place it named itself"]
  back --> opencode["OpenCode makes a copy that ends before message 3"]
  back --> pi["attn copies Pi's session file, then shortens the original"]
  codex --> final["The later turns stay readable, but cannot return"]
  opencode --> bring["Bring back returns the later turns"]
  pi --> bring
```

A real chat with each agent learned four fruits, one per message, then went back to the second. Each then named only the first:

| Agent | Read from the cache after going back | After Bring back |
| --- | --- | --- |
| Claude Code | 99.5% of the input | 99.5% |
| Codex | all of the turns that stayed | not offered |
| OpenCode | 98.7% | 99.1% |
| Pi | 98.6% | 99.7% |

In that run Codex's whole input was 81% cached, because Codex added 6,150 new tokens about its tools after the cut.

If the agent refuses the cut, the chat stays as it was, your words return to the composer, and a line says why. If the daemon stops halfway, the chat still goes back exactly once.

Some messages have no way back: one that joined a run that was working, and in Codex a few whose place it never names. agy chats cannot go back at all, because agy offers no cut at a message.

Codex chats now download codex-acp 2.17.0 with Codex 0.179.0. The next version, 2.18.0, offers the cut only in a newer protocol that attn does not speak.
