A bot can use a routine's id the way `routine_ls` prints it, and can read an ask that one of its routine runs opened.

- A script that passes a whole number for a text argument now has it read as its digits, in every command. Before, a bot that passed the printed id was refused and had to call again with a string.
- `ask show` reads asks across a bot's chat and its routine chats. That is reading only: amending, withdrawing and following up stay with the chat that asked, and the answer goes only there. `attn ask show` now offers to withdraw an ask only to an agent that oversees the asker.
