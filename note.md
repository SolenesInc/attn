# Repair a compaction test that pinned attn's capabilities

`TestAnACPChatShowsItsAgentsCompactionAsOneLine` has failed on main since 65b5ef8cad (run 52139031132, job Daemon (7)). That commit also declares `cursors` and `rewind` to the agents on purpose, and the test matched the exact old text. It now reads the capabilities and checks that `session.compaction` is among them. Only the test changes. It failed alone in all four cases before the change and passes after it.
