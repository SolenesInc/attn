# A red test of a chat's model on main is repaired

A test on `main` said that a chat went over to another model after the program that hosts its agent died. The chat did not: its new agent gets the model that the person picked. Only the test was wrong, and only test code changes.

Before attn starts a new chat, it asks the harness which models it offers. For Codex, it opens a session for that question alone and switches it through each model, to learn which efforts each one takes. The tests' stand-in for the agent reported those switches in the same list as the chat's own. So the test, which waited for "the next switch of the model", got one from the question: `gpt-6.1-terra` in place of the picked `gpt-6-luna`. It failed each time since every new chat began to ask that question.

The stand-in now reports the switches of such a question under a name of their own, as it already did for the session that the question opens.
