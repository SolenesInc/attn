Turning Bots on or off now restarts an idle Claude chat at once, so its agent has the current map of attn's commands. Before, only the artifacts, modules and surfaces settings did this, and a chat already at rest kept its old agent until its next message.

Open chats now follow every setting the catalog says the map depends on, so one added later cannot be left out. This also repairs `TestAClaudeAndEachSubagentItStartsGetTheWholeMapOnce`, which passed or failed on main by timing.
