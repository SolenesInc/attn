# Repair the chat tests that failed on main

Main's checks failed on six chat tests after chats began to run as stored tasks. The chats work as intended. The tests did not, for four reasons, and only tests change here. A fifth fault, in how recorded chats are compared, came up while landing.

**A recorded chat compared a number that depends on the machine.** An agent's journal starts with the process id of its program, so every later offset in it grows with the length of that id. The replay corrected for this in the offsets that a chat stores, but not in the error text "commit journal to 29976". The recording was made where process ids have seven digits, and CI's have five. The replay now corrects that text too.

**Two tests expected the old behavior after a failed run.** A message that waits when a run fails now stays with the chat until you send another message or press Continue. The tests now send another message and check that the one that waited is answered too, and one of them checks that nothing is sent before that. Both moved from Go to Rust, where the test kit can now follow a chat the way the app does.

**One test waited for a daemon that it was holding still.** It pauses the daemon in the middle of a chat's step, and a step now counts as work, so waiting for the daemon to finish never ended. The test now moves the clock without that wait.

**Two tests ended too early.** When you answer a question that a bot passed on, the bot is told your answer. The tests stopped before the bot got it, and now take it.

**A recorded chat fixed an order that is not fixed.** A daemon that starts asks attnx for its models while it takes up the chat, and either can be first. The replay now compares each on its own in a step where the daemon died.
