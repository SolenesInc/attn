# An Attnx chat's usage counts the summary its agent writes

When an Attnx chat goes back with a summary, its agent writes that summary beside the conversation. No run's end counts those model calls, so the chat's usage left them out, and only attn's analytics had them.

attnx now says with the answer what every call for it used (attnx 5c311e9, "Say with the answer beside a conversation what it used"). attn adds that to the chat's usage through `Step::spent_beside`, as it does for Codex, OpenCode and Pi.

| | Two runs and a summary, in the test |
|---|---|
| before | 30 tokens |
| now | 130 tokens |

- **A summary that fails** counts too, because its calls were paid for.
- **An older attnx** sends no `usage`, and nothing is added.
- **What it misses:** when attnx or the daemon ends before the answer is handled, those tokens are not counted. They are never counted twice.
- **The model:** the tokens go to the model that the chat has when the answer comes, as for a run's end. Picking another model while the summary is written books it to the new one.

No attnx release has the question yet, and `chat_go_back_enabled` stays off.

**Checked:** 8 named tests with -race, clippy and lint-harness. One independent reader found nothing above P3.
