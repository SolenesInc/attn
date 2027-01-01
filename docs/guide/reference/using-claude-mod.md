# Using the Claude mod

Attn delivers messages to your Claude Code sessions through a Claude Code mod
instead of typing into the terminal. A mod is a plugin that runs inside Claude. Rings, annotations and your messages
from elsewhere no longer race what you are typing, and Attn no longer waits for
a quiet moment in the terminal.

Your own words, such as a Quick Capture, an answer to an ask, an annotation or
a message an agent relays for you with `attn agent msg --as-user`, reach Claude
as yours, so Claude and its auto mode count an approval in them as
yours. Attn's own messages, such as the line that says the inbox has unread
items, reach Claude as sent by the attn plugin. Attn was checked against Claude
Code 2.1.337.

## What you see

- **Claude is idle.** Your message starts a turn. Claude draws a "Prompt from the
  attn plugin" line above it, which no mod can remove.
- **Claude is working.** The message waits in a band above the prompt, with
  "attn sends this when the turn ends". When the turn ends, everything you sent
  starts the next turn as one prompt, and the band clears. A message from Attn
  itself that waited too goes after Claude finishes that turn. To reach Claude
  before its turn ends, type into the terminal.
- **Claude's turn passes 5 minutes.** Your own words wait at most 5 minutes
  for a turn to end. While the band holds words of yours, its line reads "attn
  sends this when the turn ends, or types your words once the turn has run 5
  min". When the turn has run 5 minutes, Attn types those words into the
  terminal, and they leave the band. From then until the turn ends, Attn types
  your words as soon as you send them. Claude takes typed words at its next
  tool call, as if you had typed them. Attn ends what it types with Enter, so
  text you had in Claude's prompt is sent along with your words. Messages from
  Attn itself and from other agents keep waiting for the turn to end. If Claude
  asks permission in that turn, nothing is typed until you answer. Words that
  Attn took from the band are typed after your answer. A new ring waits, and a
  new annotation stays unsent so you can send it again. The next turn holds
  your words again, for its own first 5 minutes.
- **Claude's turn passes 20 minutes.** Such a turn may not end soon, so Attn
  calls it in overtime and stops holding its own messages for the turn's end.
  From then until the turn ends, the line that says the inbox has unread items
  reaches Claude at its next tool call, as sent by the attn plugin. A message
  from Attn that already waited in the band stays there until the turn ends.
- **Claude works toward a `/goal`.** A goal can keep one turn going for hours:
  each time Claude tries to stop before the goal is met, the same turn goes on,
  and Attn shows the session as working until that turn ends. The first time
  that happens, Attn stops holding your own words without waiting for the 5
  minutes: it types the ones in the band, and types new ones as soon as you
  send them, as the item on 5 minutes describes. Messages from Attn itself and
  from other agents keep waiting for the turn to end until the turn passes 20
  minutes, unless an agent sends with `--steer`. Any Stop hook of yours that
  keeps Claude going counts the same as a goal.
- **Another agent steers or interrupts Claude.** An agent that sends with
  `attn agent msg --steer` reaches the running turn at Claude's next tool call,
  and the turn goes on. One that sends with `--interrupt` stops the turn, and
  its message starts the next turn. Neither counts as your Esc. Claude reads a
  steer as from another agent, never from you. It reads an interrupt the same
  way, unless the agent relayed your message with `--as-user`. If you press Esc
  first, the message waits as any other does after an Esc.
- **You press Esc while Claude works.** Attn holds its own messages for 5
  minutes, so a session you stopped stays stopped while you decide what comes
  next. The band lists them under "Waiting in attn — sent after your next
  prompt, or 5 min after you stopped". They go out after your next prompt. If
  you send none within 5 minutes of the Esc, Attn types them into the terminal,
  because Claude takes nothing from a mod after an Esc until someone types. A
  prompt you queued before the Esc runs, but Claude does not count it as your
  next prompt, so the 5 minutes still apply. Your own words, such as annotations
  and phone prompts, are typed into the terminal, which counts as your next
  prompt. If the mod was holding your words when you pressed Esc, Attn
  types and submits them, along with anything already in the prompt.
- **Claude asks permission during a turn.** The mod takes Attn's messages. It
  takes your words too while the turn has run less than 5 minutes and no goal
  keeps it going. Claude draws no band while the question replaces the prompt,
  so nothing shows in the terminal until you answer. An annotation batch the mod
  takes leaves the panel or tile as sent. If you approve, the message
  follows the rules for a working Claude. If you refuse, with "No" or with Esc,
  the turn ends but the session is not stopped, the same as in Claude itself:
  the message starts a new turn, and so does any message that arrives later.
  Once the turn has run 5 minutes or a goal keeps it going, the item on 5
  minutes says what happens to your words.
- **Claude shows a question outside a turn.** Nothing is delivered until you
  answer it. A ring waits, and an annotation stays unsent so you can send it
  again.
- **The mod is not connected.** Attn types nothing. What it has for Claude
  waits for the mod or stays unsent, as
  [While the mod is not connected](#while-the-mod-is-not-connected) describes.

The band shows the first line of each message. A ring you read elsewhere stays
listed in the band until your next prompt.

## When Attn still types

Attn types into the terminal only while the mod is connected, and only three
kinds of input: Attn's own messages that waited out the 5 minutes after an Esc,
your words after an Esc, and your words once Claude's turn has run 5 minutes or
a goal keeps the turn going. After an Esc, Claude takes nothing from the mod.
In a long turn, the mod would hold your words until the turn ends.

## While the mod is not connected

The mod is not connected while Claude is starting, while Claude waits for you
to answer its trust question in a folder it has not trusted yet, or if the mod
failed to load. Attn then types nothing into the session, during a goal or a
turn past 5 minutes too. A ring waits for the mod's first connection and goes
through it. That covers Attn's own messages, a Quick Capture and an answer to
an ask. `attn agent msg` tells its sender that the message waits for the mod.
Words that Attn sends at once, such as an annotation or a prompt from your
phone, stay unsent with a reason that mentions the Claude Code mod, so you can
send them again. You can still type into the terminal yourself.

A session whose mod has not connected 30 seconds after it launched gets a
warning in the daemon log that gives its Claude Code version, including when
you take longer than that to answer the trust question. There is no setting
that turns the mod off: if a Claude Code update breaks it, Attn says which
version in that warning and needs a fix for it. Until that fix, the session
takes no input from Attn, and Attn does not learn when its turns end, so the
session can go on showing as working after Claude has stopped.

A session that was running when you upgraded to a version of Attn with the mod
always on has no mod, so it takes no input from Attn until you reload it. A
session that Attn resumes when its seed's wait ends loads the mod, even if the
session that set the wait ran without it, and its mail goes through the mod.

A session that was running when you upgraded to a version of Attn that shows a
`/goal` session as working until its turn ends keeps the earlier behavior
until you reload it: each time Claude tries to stop before the goal is met,
Attn takes the turn for ended, and the session shows as waiting or idle while
Claude works on.

If the daemon cannot open the socket the mod connects to, Attn refuses to
launch a Claude Code session, and the launch error says so.

## Compacting before a close

An agent can compact its conversation through the mod just before it closes
itself, as [Waits](delegation.md#waits) describes. Claude
compacts in its own way, as `/compact` does. A Claude session whose mod is not
connected can't. Typing into the session while it compacts does not stop the close.

## Sessions on an outpost

A Claude session on an outpost takes messages and compacts through its mod, the
same as a session on your home machine. If the mod gives a message back while the home is
offline or unreachable, the outpost keeps it and hands it to the home when the
link returns.

## Upgrades and restarts

Attn keeps the mod in a `claude-mod` folder in its data directory. When an Attn
upgrade changes the mod, the daemon writes the new version as it starts, every
running session reloads the mod, and the transcript shows `attn: reloaded`. Until
its mod has reloaded, a session takes no input from Attn, as
[While the mod is not connected](#while-the-mod-is-not-connected) describes.

A daemon restart keeps a message that waits for the turn to end while Claude
keeps running, on your home machine or on an outpost: the mod holds the message,
and hands it back if you press Esc. A turn that runs through the restart counts
its 5 minutes again from the moment the mod reconnects. A restart loses words
of yours in two cases, and you need to send them again. In the first, the mod
had handed them back and Attn had not typed them yet, as happens while Claude
asks permission. In the second, the restart comes with an upgrade that changes
the mod, and the reload drops the message the mod held.
