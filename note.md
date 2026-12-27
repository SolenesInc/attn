An agent that waits for you no longer goes missing from the queue.

The daemon tells the app about sessions in two ways: a message about one session, and now and then a list of all of them. The list was sent outside the order of the other messages. A list read just before an agent began to wait could arrive after the news that it waits, and the app kept the older state until that agent changed again. This also made the native-agent-queue scenario fail on main now and then.

The list now goes out in the same order as the other messages, also when you change profile. Other messages wait while a list is built: 2.4 ms at the median and 4.4 ms at most with about 50 sessions, in a debug build.
