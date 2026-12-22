**attnx chats (experimental, off by default).** attnx, attn's own agent, can now write a program that calls its tools. Such a program starts without asking on Accept edits, because it does nothing by itself: each command that it runs still asks.

**Fixed:** when an attnx chat had lost its session, words sent in the moment before the old process ended were given back unsent. They now start the new session. This was also why `TestAnAttnxChatWhoseSessionIsGoneSaysSoAndTheNextWordsStartANewOne` sometimes failed under load. The test now sends its words at that exact moment.
