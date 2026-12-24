A daemon test that sometimes hung for a minute on CI no longer can. Nothing changes in the product.

The test sends a chat message, switches the app to another profile while that message is being delivered, and then sends a second message to check that the chat still answers. It did not wait for the chat to finish the first message. When the second one arrived early, attn did what it should: it added the words to the turn already running. The test's stand-in agent takes such words without a separate reply, so the reply the test waited for never came.

The test now waits until the chat has gone from working back to idle before it sends the second message. It still checks that the first message was answered and that the app gets no result for a chat in the profile it left.
