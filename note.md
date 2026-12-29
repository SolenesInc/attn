A chat on attnx says again that a background command finished when it ends just as you send a message.

Since ffbd37b196 the chat leaves that notice out while a run is open, but it took a message that was only on its way for an open run. It now goes by the run that attnx itself has open. Commands that end in the middle of a run still add no notice. This also turns the red Daemon (2) test on main green.
