# The kept agent's test holds no ring that nobody releases

`TestAKeptAgentOpensItsTurnAfterAQuietOccurrenceWhenTheResultNeedsTheUser` (`join_queue_false`) hung once for 60 s in a landing gate. The fault was in the test, not in attn.

The test stopped the daemon at each inbox ring, only to learn that the ring had come, and released it at once. It did so for two rings. The fourth occurrence, which brings the closed agent back, rings a third time. That ring normally came after the test's last question whether the daemon is idle. When it came before, the held ring kept the daemon busy until the 60 s guard ended the test.

The test now listens for the rings without holding them. With the ring forced to come before the question, the old test fails with "a new run: the job runner was still busy after 1m0s", and the new one passes in 1.2 s.
