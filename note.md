# An Attnx chat says which agent it wants to start, and attn works with the coming Attnx

An Attnx chat can start other agents and change them. In Accept edits it asks you first. The card now names the agent and shows its task. For a change it names the agent, also when the chat gave only its id, and shows each new setting on its own line:

![A card asks to update the agent Front, with high effort and two tools](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6cad8b2866c5fea084bb13c82b5dbcfa0e457a8de81cc9e73a0eb9759a833777.png)

**An agent is no longer lost when attn is killed as it starts.** attn first records a new agent and then saves its task. When attn was killed between the two, it archived the agent and lost the task. Now it keeps the agent, which starts once and reports once.

**The Attnx program decides how its chats run.** The next Attnx can run all chats of a profile in one process, a server. The released 0.1.13 cannot. attn now asks the program itself, so `attnx_server_enabled` works with either one. The setting is still off for everyone.

```mermaid
flowchart TD
    S{attnx_server_enabled} -->|off| P[One process per chat]
    S -->|on| H{Does serve --help list --socket?}
    H -->|no, such as 0.1.13| P
    H -->|yes| O[One server for the chats of a profile]
```

Attnx can change under a chat: a newer one arrives, the setting is turned off, or a release is withdrawn. The chat then goes on from the copy that attn keeps. While the setting is off, attn skips releases that add the server.

One limit: if a release is withdrawn while a chat is in the middle of a run, and the server then dies, that chat waits until an Attnx with a server is installed again. Its messages are kept. So a bad release needs a repaired version, not a withdrawal.

The user guide now says what to do when Attnx cannot open its saved chats. Agents now read that an agent started with their harness's own tool is not a delegation.
