# The phone app

The attn phone app shows your agents on an iPhone or an Android phone: your crew, the queue of agents
waiting for you and the ones working, the agents waiting on their own work, and
the Garden, where you read seeds, add notes and move them. It also opens the
notes in your Notebook. The phone reaches your computer through Attn Cloud, which relays
end-to-end encrypted traffic it cannot read. Phone access is experimental and
off by default.

## Install the app on an iPhone

The app is in beta and installs through Apple's TestFlight app, not the App
Store.

1. Ask the person who runs attn's App Store Connect account to add you as a
   tester. Give them the email address of your Apple Account.
2. On the iPhone, install **TestFlight** from the App Store.
3. Open the invitation email from TestFlight on the iPhone and tap
   **View in TestFlight**. If you are an internal tester, TestFlight lists the
   app without an email.
4. In TestFlight, tap **attn.codes**, then **Install**. The app shows on the
   Home Screen as **attn**.

TestFlight installs new builds as they come out when **Automatic Updates** is on
for attn.codes. A TestFlight build stops opening 90 days after it was uploaded,
so keep updates on.

## Install the app on an Android phone

The app is in beta and installs through Firebase App Distribution, not Google
Play.

1. Ask the person who runs attn's Firebase project to add you as a tester. Give
   them the email address of your Google Account.
2. On the phone, open the invitation email from Firebase App Distribution and
   follow its link. Sign in with Google and accept the invitation.
3. Install **App Tester** when the page offers it. Android asks you to allow
   installs from your browser; allow them.
4. In App Tester, open **attn**, download it and install it. Android asks once
   more, this time to allow installs from App Tester.

When a new build comes out, Firebase emails you. Open App Tester and update
attn there. An update keeps your pairings.

## Pair the phone with a profile

A pairing connects the phone to one profile of one computer. The phone sees
that profile's agents and nothing else. Pair once per profile you want to see.
The app merges every pairing into one queue.

1. In attn on your computer, open **Settings → Phones** and turn on
   **Phone access**. attn connects to Attn Cloud.
2. Under the profile you want, click **Pair a phone**. attn shows a QR code. The code works once and expires
   after 10 minutes. Click **Show a new pairing code** for a fresh one. Click
   **Cancel**, leave **Settings → Phones**, or quit attn to end it.
3. On the phone, open attn, tap **Pairings**, then **Scan a pairing code**.
   Allow the camera when the phone asks.
4. Point the camera at the QR code. The app returns to **Queue** and lists the
   profile's agents.

## Talk to your bots

Your bots stand by name in the **Bots** section at the top of the **Queue** tab,
and in no other section of agents. A row shows what the bot said last, or what it
is for while it has said nothing, and the time of that message.

- **Three dots** on the picture: the bot itself is busy.
- **A glow** around the picture: a worker or a routine runs for the bot.
- **A number**: messages you have not read.
- **A pink ?**: the bot, or an agent that works for it, waits for your answer.
- **A red dot**: the bot's chat is in a failed state.

Tap the row to open the bot's chat. While a question waits, its **?** also shows
at the top of the chat: tap it to go to the oldest question, whose border lights
up. Answer it right there. The small words above a question say which work or
routine it is about. A bot's question in the **Asks** section, and its
notification, open the chat at the question too. Opening the chat clears the
number, on your computer too.

Tap the **i** at the top of the chat for the bot's details: its profile, its
instructions, what it remembers of what you told it, its skills, its routines and
its workers. You can read them there, and search the workers.
To change the model, open the bot's details on your computer. To change anything
else, tell the bot, or open its details there. Tap a
worker, in the details or in the chat, to see its terminal or its chat. Tap one
that waits for you to go to its question. A worker whose agent is closed opens the
seed with its result.

The glow, the last message, the **?** at the top of the chat and the details need
an attn on the computer that is at least as new as the phone's.

## Talk to your crew

The **Crew** section comes after your bots in the **Queue** tab, above your asks
and every other agent, with the Chief first. A member keeps its row whatever it is doing:
the row shows its state, and a member that is waiting for you still counts in the
waiting number at the top. With several profiles paired, each row shows its home
and profile.

A member with a session opens like any other agent, and its session screen is
headed with the member's name. A member between sessions shows
that state: tap the row to start a session. The row shows progress until the
session arrives, and then opens like any other. If the computer refuses the
start, the row says why, and you can tap it again. If the session ends at once,
the row goes back to showing the member between sessions. A member on a computer or outpost the phone cannot reach
stays in the section and shows **offline**.

A computer that runs an older attn sends no crew data, so the phone lists its
members with its other agents and shows no members between sessions.

## Share to an agent from another app

On an iPhone or iPad, you can send a picture, a PDF, text, a link or another
file to an agent straight from the app that shows it.

1. In the other app, tap **Share**, then **attn**. If attn is not in the row of
   apps, tap **More** and turn it on.
2. Pick the agent. The Chief comes first, then the agents you used last. A
   member between sessions wakes up for what you send.
3. Add a note if you want, and tap **Send**.

The agent gets a message with your note and a command that saves each file on
the computer it runs on. A file can have up to 50 MB, and one share up to 20
files. attn turns an iPhone photo (HEIC) and other pictures that agents rarely
read, such as TIFF, into a JPEG, and halves the sides of a photo above 4096
pixels until it fits. A drawing in PNG and every other file go as they are.

If your computer sleeps or the connection drops, the sheet says that nothing was
sent and offers **Try again**. Nothing goes out later by itself.

Android has no share sheet for attn yet.

## Read and drive a chat

An agent that you started as a chat opens on the phone as a conversation, not a
terminal. In **Queue** and the chat header, each chat shows its agent logo in the
color of its state (offline, failed, needs approval, waiting, working, or idle),
while bots keep their picture and status dot. A thin line in the queue's tree
shows an open circle instead. Against an older attn on your computer, chats show
the generic agent mark instead of agent logos.

A finished turn shows the agent's words in the order it wrote them. The work
between them folds into lines such as `Worked for 1m 19s`, with a count of what
the agent did. Tap a line to read the steps. Tap a step to see the command with
its output, the lines an edit changed, or the file the agent read, with a button
that copies it. A long thought shows its first three lines until you tap it. A
line that says the conversation was compacted stays where it happened.

While the agent works, a card above the message box says for how long, how many
calls it made since its last words, how many failed, and what it does now. Tap
the card to show those calls in the chat, and tap it again to fold them. The card
also says what the agent runs in the background, such as `2 in the background`.
Tap that line to list the commands and subagents, and when each started. The card
stays while something runs in the background, also after the agent has finished.
While a call waits for your OK, the approval takes the card's place.

An Attnx agent can run a program, a script that makes many tool calls. While the
agent waits on a program, two buttons appear under the program in the chat.
**Move to background** lets the agent keep working while the program runs.
**Stop** ends only that program, not the agent's turn. A program in the
background keeps its **Stop** button in the chat and in the card above the
message box until it finishes. Against an older attn on your computer, these
buttons do not show.

A bot's own chat shows its messages, its cards and the calls that wait for you,
and no other work.

Under its title, a Claude Code or OpenCode Go chat shows a column for each usage
limit of your plan, as [on the computer](sessions.md#usage-limits). Tap the
columns to read them in words, and tap them again to close that card.

The message box shows the chat's model and effort, beside **Attach**. Tap the
name to change them. The sheet has a tab for each agent on the chat's machine.
Pick an agent, a model and an effort, then tap **Use …**. When the chat moves to
another agent, that agent gets the messages and tool calls so far. If a reply is
running, the current agent finishes it first. An agent that is not signed in has
no models to pick until you sign in on your computer. Your unsent message stays.
The phone does not show the button in a bot's chat, or against an older attn on
your computer.

The button at the end of the message box changes with the chat:

- **Send** starts a turn while the agent is idle.
- **Steer** shows while the agent works and your message has words, pictures or
  files. Tap it to add the message to the running turn. Touch and hold it to
  make the message wait for the turn's end.
- **Stop** shows while the agent works and your message is empty. The phone asks
  before it stops the turn.
- **Queue** shows while the agent compacts the conversation with no turn running
  and your message has words, pictures or files. The message waits until that is
  done.

The header counts the messages that wait. Tap the count to read them. When a run
fails, you stop a turn, or going back fails, your unread messages return to the
message field, ahead of anything you typed since, with their pictures above the
words. **Show start** goes to the first of the words.

Messages show pictures attached from the computer or the phone. Tap one to see
it full screen. The computer sends the phone a smaller copy of a very large
picture, while the agent gets the full copy stored on your computer.

Tap **Attach** in the message box to add photos or files from **Photo
Library**, **Take photo**, **Choose file** or **Paste photo**. Photos upload to
the chat and send inline (large chat photos are scaled down before upload).
Other files upload to the agent's machine and send their path so the agent can
read them directly. You can send photos or files without words, and **×**
removes one. **Send**, **Steer** and **Queue** stay disabled until every
attachment is ready. On a short screen, a summary chip such as **2 attachments**
stands for the tray; tap it to hide the keyboard and see the thumbnails and
files. You can also attach photos and files to file questions and your note in
an ask. Against an older attn on your computer, the phone hides **Attach** in
chats and ask notes, and shows file questions as "Answer this in attn on your
computer."

While a turn is stopping, a **Stopping** line with a ticking clock shows above
the message field. After you stop a turn, **Continue** lets the agent go on.

- **Failed runs:** a card in the chat says what went wrong, with **Compact**
  when the conversation is too long for the model, **Details** to read the
  error, and **×** to dismiss. When the card
  scrolls out of view, a bar above the message field shows the same failure.
  Dismissed or fixed, the card becomes a one-line row that opens to the error
  when details are available.
- **Failed presses and model choices:** a press that did not work (such as
  sending, stopping, continuing, compacting, going back, attaching, dismissing,
  or answering an approval), or a model, effort, or mode choice that fails, also
  one made on your computer, shows a bar above the message field.
- **Failed mark:** a resting chat with a failed run shows a failed mark on its
  agent logo (or a red dot for a bot) and appears under **Your turn** until you
  dismiss it, send a message, or compact a full conversation. A failed model,
  effort, or mode choice keeps the failed mark until you dismiss it or make a
  newer choice.

Failed marks in **Queue** and **Bots**, failures of accepted choices, synced
dismissal, and **Stopping** started from another device need an updated attn on
your computer (against an older one, dismissing a failure card hides it only on
the phone).

When the agent needs an approval, a panel above the message field shows the
request and your answers.

Each chat has one unsent message, with its pictures, which the phone and your
computer share. Start it on one and finish it on the other. It stays when you
close the app. What you write while the phone has no connection stays on the
phone and reaches your computer when the connection is back. If the message
changed on both sides meanwhile, the message field shows both versions.

The phone shows the message as Markdown. If you format words on your computer
and then edit the message on the phone, your computer shows the Markdown signs,
such as `**bold**`. The agent gets the same message either way.

If the connection drops while you send, the phone sends the message again when
it is back, and the chat gets it once. If you close the app first, the message
returns to the message field instead.

## Agents that are starting

An agent that is starting is listed under **Other agents** with the step its
start is on, such as making its worktree. If the start fails, the row says which
step failed and why.

## Agents waiting on their work

An agent that runs `attn seed wait` sleeps until something it is waiting for happens
or its deadline comes. The **Waiting** section of the **Queue** tab lists these
waits, soonest deadline first, as the computer's Waiting section does. Each row
shows the seed, the agent, the note it left itself, what else ends the wait
early, how the agent wakes, and how long until the deadline. A row in red says
why waking the agent would fail now.

- Tap **Wake now** to wake the agent at once with its note. A row whose
  resume is blocked offers no Wake now; resume it or hand it over on the
  computer.
- Tap **Cancel**, then **Cancel wait**, to end the wait without waking anyone.

**Ended today** lists the waits that ended in the last day, with what ended each
and whom it woke. The agents whose turn it is are listed under **Your turn**.
A computer that runs an older attn sends no waits.

## Notifications

The phone notifies you when an agent stops after your prompt or a
[Quick Capture](quick-capture.md), when an agent needs an approval, when an
agent that opened its turn with `attn turn open` stops, and when an agent sends
you an ask. A chat that finishes its reply notifies you only when its agent
opened the turn, or when the reply leaves a background task running and attn
judges that the agent needs your answer. A reply that only ends with a question
sends nothing.

When an agent only tells you something, the button under it in the app is
**Dismiss** until you write a note or attach a file, and then **Send**. If the text is a few
short paragraphs with no headings, lists, code, pictures or links, and follows up
no earlier ask, the notification shows all of it, with **Dismiss** to close it
without opening the app.

A stop that one of attn's own notifications started, such as a delegate's
message or a pull request update, sends nothing to the phone in any flow. In
queue flow with quiet notifications off, the agent still goes into your queue,
and the phone stays silent. If the agent opened its turn, such stops notify you
once for that turn. A failed run, such as on a usage limit, notifies you in any flow with "run
failed" and no message text, so an earlier answer never reads as the result of
that run.

While you are at a computer that runs attn, the phone stays silent. You count
as away once `activity.presence_idle_seconds` (90 by default) have passed since
your last input to any app on that computer, or from the moment its screen
locks, and the phone then gets the notifications that still need you. An ask
you answered, an approval you gave, and a stop you answered or settled send
nothing. When one of attn's own notifications runs the agent after its stop and
takes it out of your queue, you still get that stop's notification. Held
notifications survive a restart of attn and go out once the same time passes
after it without input, and turning off **Phone access** drops them. To get
every notification at once, turn off **Hold notifications while I'm at the
computer** in **Settings → Phones** on the computer, which also sends what is
held.

### Answer from a notification

The notification for a chat's reply shows the chat's title and the first line of
the reply as plain text. Expand the notification, or touch and hold it, and tap
**Reply** to answer without opening the app. The chat gets your words once. If
they cannot be sent, the phone says **Not sent** with the reason.

When a chat's agent needs an approval, the notification shows the command with
**Now**, **Refuse** and, for a command you can allow for good, **Always**. For a
command longer than the notification shows, it offers **Refuse** alone. On
Android, you can write why you refuse, or tap **No reason**. On iOS, **Refuse**
sends at once. To give a reason, open the chat.

Tap a notification to open its ask, chat or terminal. The notification of a
chat's approval opens the chat with that request selected. If the request was answered in the
meantime, the chat selects no other. When more requests wait, **Review next**
shows the next one.

### Choose which agents notify you

Each profile chooses which of its agents notify its phones: all agents (the
default), none, or chosen roles: **Chief & crew**, **Orchestrator**,
**Builder**, **Pathfinder**, **Prototyper** and **Other agents**, which covers
every agent started with no role or another role. **Always notify asks**, on
by default, lets an ask through from any agent, so a question is never lost
silently. Choose them under **Notifications** in **Settings → Phones** on the
computer (for the profile you have open), or on the phone: tap **Notifications**
on the home's row in **Pairings**. From a shell, run `attn settings set
phone_push.roles crew,builder` (or `all`, `none`) and `attn settings set
phone_push.asks_always off`.

An agent's own setting wins over these: **Phone notifications…** in its menu
on the computer, or the bell on its screen on the phone, can mute one agent or
let every notification of a muted role through. A phone's own default level
and **Pause** still apply on top.

## Read and tend the Garden

The **Garden** tab lists the open seeds of every paired profile: plots with how
far their children have come, then the seeds growing, ready, blocked and
parked. Tap a seed to read it: its state and tender, its body, the seeds that
are part of it, its checks and the newest entries of its log. The seed stays
current while you read it: when an agent adds a note or edits the body, the
phone reads it again, and it catches up whenever it connects to the home
again, such as when the app comes back to the foreground.

- To add a note to the log, write it under **Log** and tap **Add note**. The
  note is yours, as one written on the computer is.
- To park, harvest, wither or replant a seed, tap the move, write the reason,
  and confirm. The move works as it does on the computer's Garden board: it
  moves a seed an agent tends, and the log records that you moved it.

Images in a seed's body open on the computer. A seed whose body is larger
than the phone can take in one message says so; read it on the computer.

When the phone cannot reach a profile, the Garden says so at the top, and does
not call a Garden it has not received empty. The profile's seeds stay in the
list as they were at the last connection, greyed and labelled offline,
unreachable or connecting, until the home sends its Garden again.

## Read the Notebook

The **Notebook** tab shows the notes and files in the paired profile's Notebook.
When the Board is on, the tab lists your [boards](#draw-on-the-board) first.
Then come the ten notes that changed last, and then the folders and files.

- To find a note, type part of its name, title or folder in the search field. It
  also finds boards by name. The search does not read the text inside notes.
- Tap a folder to list it, or a note or file to open it. Links to other notes
  open on the phone, and **Back** returns through the notes you came from.
- A picture in a note shows as a link with its name. Tap it to see the picture.
- With several profiles paired, choose the profile at the top.

To edit, move or delete a note, use your computer.
Hidden files, and anything outside the profile's Notebook, stay on the computer.

The computer must be connected to list or open a note. If it runs an older attn,
the tab says that attn on it needs an update.

## Comment on a note

An open note has a comment field at the bottom. The line above it says who gets
the comment: the profile's Chief, and any agent that you invited to the note with
Collab.

- To comment on the whole note, type and send.
- To comment on one part, first tap its paragraph, heading, list item, table or
  code. The field shows the part, and **×** goes back to the whole note. Links
  and diagrams still open when you tap them.
- To read the comments and the replies, tap the number of comments above the
  field. You can reply to them on your computer.

The comment also shows on the note in attn on your computer, because it turns on
Collab for the note. When you turn Collab off there, the comments no longer show
there, and the agents stop seeing them. attn shows no comments on other files in
the Notebook, such as pictures and `.attndoc` files: the agents still get yours,
and the phone says that only they have it.

When the note holds the same part more than once, or that part has changed since
you opened the note, attn cannot tell which part you mean. The comment then goes to the
whole note and quotes the part, and the phone says so.

A comment that you send while the computer is away stays on the phone, also when
you close the app. The phone sends it once when the computer is back. When the
computer refuses a comment, the note says why, and you can send it again or
discard it. The Notebook tab lists each note with a comment that waits.

Commenting needs a recent attn on the computer too. The phone says when the
computer needs an update.

## Review a plan

On a seed, or on a note in the Notebook, tap **Review** to read it as a plan and mark it up. It works the same on an iPhone, an iPad and an Android phone.

1. Tap a paragraph, heading, list item, table or code block. For a diagram, tap **Mark this diagram**.
2. Choose **Change**, **Remove** or **Question**, and add a few words. **Remove** needs none.
3. Tap **Add mark**. The mark stands in red under the paragraph. Tap the mark to change or delete it.
4. When you have read the plan, tap **Send**. The agent gets every mark in one message, each with its paragraph.

Nothing leaves the phone before you tap **Send**. Your marks stay there when you close the app. If the computer is away when you send, the phone keeps the marks and sends them once when it is back.

The line beside **Send** says who gets the marks: the agent that tends the seed, or your Chief when no agent tends it. The marks on a note go to your Chief.

The agent then revises the plan and answers each mark. Open the review again to see:

- **What changed:** the words that the agent took out are struck, and the new ones are green. **Hide changes** shows the plan as it now reads.
- **The answers:** each stands under its paragraph, settled with a ✓ or as "Needs you". **Go to it** takes you to the first one that needs you. To reply, mark the paragraph again and send.

The changes compare the plan with its text when you first pressed **Send**. If a marked paragraph is gone by then, its mark stands at the top with the paragraph's words. Marks that you send while an answer is missing join the same review. Once every mark has an answer, your next **Send** starts a new review from the plan you are reading. The settled marks then go away, and those that need you stay until you reply to them.

A review needs a recent attn on the computer too. The phone says when the computer's attn is too old.

## Draw on the Board

When **Board** is on in the computer's **Settings → Experimental**, the
**Notebook** tab lists your boards, the one you opened last first. These are the
same boards and pages as [the Board on the computer](desktops.md#the-board),
with the same tools. A narrow screen, such as an iPhone held upright, has no
**Fill** button.

- Tap a board to open it. If you have more than three, tap **Show all** to see
  the rest.
- To write something down at once, tap **New** at the top of the tab. It opens an
  empty board of paper pages with the pen picked, named by its day and time. attn
  keeps the board once something is on it. The computer must be connected when you
  tap **New**.
- To rename or delete a board, tap **⋯** beside it in the list. Deleting asks
  first and removes all its pages, and you can't undo it.
- To rename or delete the open board, or to change it to open space, tap its name.
- With the first tool, **Select, move and resize**, tap an item to select it, then
  drag to move it. Drag beside the items to move the page. A touch draws nothing
  with this tool, and the Board opens with it.
- Tap the pen to draw by hand, and tap it again to put it away.
- Move two fingers to move and zoom the page, with any tool.
- With an Apple Pencil on an iPad, rest your hand on the screen while you write.
  Once the Pencil has drawn, only the Pencil draws until you pick the tool
  again, and your hand leaves no marks.
- To ask an agent about the page, pick the agent at the bottom, write a message and
  tap **Send**. The agent gets your words with a picture of what is on the screen.
- A page you have not opened on this phone before shows **Loading the page…**
  until the computer has sent it.

The phone keeps what you draw and write until the computer has it. You can go back
or close the app at once, also without a connection. The phone sends the rest
when the app is open and the computer is reachable again.

Boards also open without a connection, even after the app was closed. A page shows
what was on it when this phone last had it from the computer, with what you drew
since. The phone keeps the pages that you opened on it in the last seven days, and
may drop them sooner when it runs out of space. **New** needs the connection, and
so does renaming or deleting a board or page.

If someone changed the same item on the computer meanwhile, their version stays.
If the board or page was deleted, what you drew there is not saved. The phone
tells you in both cases. If a message you sent is refused after you left the
Board, the phone shows your words again so that you can copy them.

## Open or copy an id

In chats, asks, seeds and notes, the phone links the ids of your agents and seeds,
such as `ag-7yd2rk` and `s-7k3f9m`, and your seeds' slugs of two words or more.
A name that two of them share stays plain text.

- Tap a link to open the agent or the seed. The agent or seed of a link in a
  terminal opens in the same way.
- Touch and hold a link, or an agent or seed whose row shows no title, to choose
  **Copy ID**, **Open agent** or **Open seed**. An agent's id is copied in its
  short form, `ag-` and six characters.
- Tap an id that is not a link, such as the one under a seed's title, to copy it.
  In a terminal, tap an id or a slug that the agent printed as plain text. Touch
  and hold it to select text as before.

Links need attn on the computer to be recent. With an older one, short ids and
slugs stay plain text, and full ids still link.

## Open a session's files

Tap **Files** at the top of an agent's terminal, or the folder at the top of a
chat, to list the files that the agent edited, opened or sent with attn, and
those that its chat or its terminal mentioned. For a terminal, that is every path in
the last 1000 rows, also one that you typed or a command printed. The latest come
first, and a path in a terminal counts from when the phone first found it. Tap a
file to open it.

A tap on the path of a listed file also opens it, in the terminal and in a
chat's messages, also when the path goes on over two rows.

A comment on a file goes to the agent whose list you opened it from, or to the
crew member that the agent runs. It works as [on a note](#comment-on-a-note),
with these differences:

- In attn on your computer, only a Markdown file on that computer shows the
  comment. For any other file, also one of an agent on another machine, the agent
  gets the comment as a message, and the phone says that only the agent has it.
- **Queue** lists each file with a comment that waits.
- An agent that you closed takes no more comments, and its files no longer open.

The list holds only files on the agent's own machine that are still there.
Hidden files, files in another profile's Notebook, and links that lead out of the
agent's folder stay out. Of the files from
before you updated attn, it holds those that the agent edited and those that its
terminal still shows.

The phone cannot edit, move or delete a file. The list needs a recent attn on
the computer, and says when the computer needs an update.

## Remove a pairing

- To stop a phone reaching a profile from the computer, click **Revoke** next
  to the phone in **Settings → Phones**.
- To remove a pairing on the phone, tap **Forget** on the pairing in the app's
  **Pairings** tab, or on a profile the queue lists as not connected. The phone
  asks your computer to revoke it first, so the computer stops sending that
  profile's notifications, then removes it. When the computer is not
  connected, refuses, or runs an older attn, the phone says that the profile's
  notifications keep arriving until you revoke the phone on the computer.
  **Forget anyway** then removes the pairing from the phone alone.
- To disconnect every phone at once, turn off **Phone access** in
  **Settings → Phones**.
