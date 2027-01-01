# A phone hears again that a chat closed

A phone or an app that shows a chat keeps a watch on it. When the chat closes, the watch must end and say so.

Until now the watch ended only because attn deleted the log of the chat. Some chats keep their log for 30 days after they close, so that they can resume: the chats of a bot's workers and, since 005ce1eacf, all attnx chats. For those the watch stayed open and never said that the chat had closed.

The chat now ends its watches itself when it closes, whether its log stays or not. After a resume, a new watch shows the earlier messages and the new ones.

The pictures in a closed attnx chat stay as long as its log does, so that they are there after a resume. They go with the log after 30 days. The test that expected them to go at once now says this for attnx chats, and still expects it at once for Claude and Codex.

This repairs the two failures of CI run 53088488881.
