When a command that an agent left running in the background ends, the chat now says so in one line that names the command. Before, a command without a description printed its whole script into the chat.

An agent runs a script of 30 lines in the background without saying what it is for. Claude Code then uses the script as the task's description. This is what the chat said when it ended:

```text
Before
cd ~/projects/shop
for a in unit web; do cp /tmp/${a}.log /tmp/${a}-2.log; done
{ echo "# Landing 2"; for f in unit web types; do echo "## $f"; done; } > /tmp/evidence.txt
land > /tmp/land.log 2>&1 completed

After
Finished in the background: cd ~/projects/shop
```

The line starts with how the command ended: "Finished in the background", "Failed in the background" or "Stopped in the background". After that comes the description, or the first line of the command when it has none. The same first line stands in the list of what runs in the background, above the message box.

The daemon writes this line, so the desktop app and the phone app both show it, for Claude Code chats and for chats of attn's own agent. Notices that a chat already holds keep their old text, because attn saved them as words.

This is the first of four landings that make a chat on the phone look like the one on the desktop.
