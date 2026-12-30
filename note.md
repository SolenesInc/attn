# A message from the Board is short, and carries what you were still writing

The Board is experimental and off by default. When you send a message from it, the agent's terminal now shows your words first, then which board and page you mean, what is selected, and one command. It used to show about 20 lines of instructions each time.

Before:

![The agent's terminal before, full of instructions](https://land-feed.caketroll.cloud/m/SolenesInc/attn/34753155bf173de635c5e111089ca3ca161b64506a8edaa6bd21f33fc3cb9aa9.png)

After:

![The agent's terminal after, six lines](https://land-feed.caketroll.cloud/m/SolenesInc/attn/296617c203b5a42f272b0a097e1d7e560352dea00c7b9603f4eea3865caa0ced.png)

## Where the instructions went

`attn module guide board` prints how to read and change a board. The message names that command, so an agent that has never seen a board finds it. Two fresh agents were given only the short message. Both ran the command first, read the page, and changed the right item without moving the others.

The line about an attached file is shorter too. Quick Capture and asks use the same line.

## Sending while a box is open

If you typed in a box and pressed Send without leaving it, the agent used to read the box's old words. The Board now saves the box before the message goes.

If an agent changes the box while you write in it, the Board shows the agent's words under your field. Your words win when you finish, the Board says that they replaced the agent's, and Undo brings the agent's words back. If the agent erases the box meanwhile, your words bring it back.

![A box being written in, with the agent's words under it](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ae2e7009a5466dd80788a2bb5e53247a411111791dee12d1a9793f2e1ce2330a.png)

## How it was tried

On a test copy of attn in a virtual Mac, with a stand-in agent that only shows what it receives. The "before" picture uses the old Board with the new attachment line, so the old message was slightly longer than shown.

## Also here: the landing checks on a Mac with an old Python

`make check-cli`, `check-native` and `check-rust` need Python 3.11 or newer since today. On a Mac whose `python3` is the system's 3.9 they stopped with an import error. They now pick the first installed Python that works.
