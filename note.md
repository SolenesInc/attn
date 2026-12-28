An agent no longer reads that its message was taken when the worker closed before reading it.

When an agent writes to a worker, attn answers in one of two ways: "notified" when the worker has been told, or "queued" when the message waits.

There was a gap between the two. attn told the worker about the message, you closed the worker at that moment, and the worker never read it. The sender still got "notified", so a bot could count on an answer that nobody was going to give.

The sender now reads that the worker is gone and that the message waits for its return. The message was never lost, because the worker finds it when it comes back. Only the answer to the sender was wrong.

A test that covers this failed once on main today, because it met this order by chance. It now goes through that order every time.
