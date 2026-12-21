# Views

Experimental: turn on **Surfaces** in **Settings → Experimental**, or run
`attn settings set surfaces_enabled true`.

A view is a screen an agent makes for you without writing any code. The agent
writes a short markdown file, and Attn draws it in a tile: lists, questions,
clips, charts, and buttons, all usable by keyboard. While **Modules** is off,
your Home desktop is made of views too, and any agent can change them for you.

## A view for one task

An agent can open a view beside itself when you want to go through many items,
explore data, or watch something change. Ask for one in your own words, such as
"let me check these twelve clips" or "show me the state of CI on main".
The agent writes the view and opens it with `attn open`. When an agent needs a
decision or an answer from you, it opens an ask instead.

When you must try something before you decide, such as two key flows, the ask
links a view. With **Artifacts** on, as it is by default (**Settings → Agents and
models → Session defaults**), Asks
draws the view beside the question. Cmd+Option+→ (Ctrl+Shift+→ on Linux) moves
the keyboard into the view, Cmd+Option+← (Ctrl+Shift+←) moves it back, and
Cmd+Shift+Enter (Ctrl+Alt+Enter) gives the view the whole sheet and back. With
**Scripted tiles** on too, a view's script can fill in the ask's answer as you
try it. You answer in the ask, and nothing is sent until you send it. On the
phone, the ask says the view opens in Attn on your computer, and you can still
answer it there.

Go through the view by keyboard:

- The highlight starts on the first part of the view that takes keys, so the
  keys below work at once. j and k, or the arrows, move it. Enter, ←, and →
  fold a group of rows, or a whole item under its heading, such as one chat
  with its reply line.
- On a question, a digit picks a choice. On a multi-choice question, pressing
  the same digit again unpicks it. Press e, or Enter on a text question, to type
  in its field, and press Esc to leave it.
- On a question that takes a file, Enter opens the file dialog, and Backspace
  removes the file.
- In a view that shows one item at a time, Enter keeps the item, s skips it,
  ← and → step between items, and f answers it with a file.
- Space plays or pauses a clip, and Shift+← and Shift+→ skip back or forward
  5 seconds. Clips do not play on Linux yet.

When you are done, press **Send**, or Cmd+Enter (Ctrl+Shift+Enter on Linux).
The agent gets one line that sums up your answers, such as "7 kept, 4 changed,
1 skipped", and the path of a file holding them all. Your answers stay in the
view after you send and survive restarts, so you can change one and send again.

## A live view

An agent can also make a view that keeps itself up to date, such as the state
of CI on main or the weather. It gets its values from a command that Attn runs
again and again.

Opening a view runs nothing. A notice at the top of the tile names each command,
how often it runs, and the machine it runs on. Press r or click the notice's
button to start the commands. From then on, Attn runs each command while a
window shows the view, and keeps each command's last values on that machine. A
view that shows again, from another desktop, in a tile you open again, or after
a restart, draws those values at once until its commands run again. When a
command fails, the view keeps its last values and says why.

When a command or a script it runs changes, Attn stops that command, fades its
last values, and shows what changed. Nothing runs again until you press r. An
agent can never run a program through a view without you seeing it first.

A view's own buttons work the same way: they stay off until you start the view's
commands. Each button shows the letter that presses it, and a button that asks
first opens a dialog with focus on Yes.

## A tile the agent draws

Experimental: also turn on **Scripted tiles** in **Settings → Experimental**,
or run `attn settings set scripted_tiles_enabled true`.

When the parts of a view cannot show what you need, such as a board whose cards
you drag, a chart you explore with the pointer, or a small game, ask the agent
for a tile it draws itself. The agent writes a short script beside the view,
and the tile runs it in the app on your machine.

- The script draws the whole tile. It gets the values of the view's commands
  and files, and it can run one of the view's own commands when you press
  something in it. It cannot read your files, reach the network, or start any
  other program.
- When the tile has the keyboard, your keys go to it. Esc gives the keyboard
  back to Attn, and Enter on the tile hands it back. Attn's own shortcuts, with
  Cmd, Ctrl or Alt, always stay Attn's.
- What you do in the tile can become answers the agent gets when you press
  **Send**, as in any view, and the tile finds them again when you open it
  later. Anything else the tile holds is gone when you close it.
- The tile runs only while you can see it. A tile that takes too much time or
  memory gets fewer frames, and then Attn stops it with a card that says why and
  a **Restart** button, while the rest of Attn keeps going. A script with a
  mistake shows a card with **Reload**, and the agent reads the same mistake
  with `attn view read`.
- When the agent changes the script, the tile starts over with it at once.

## What an agent sees and does in a view

While a window shows a view, the agent can save a picture of its tile and press
keys in it to check its own work. In a tile it draws, it can also move a pointer
of its own over the tile, and press and drag at a point. The keyboard stays in
the tile you are using, and your pointer stays where you left it. The tile shows
where the agent's pointer was last until you move your own pointer over it.

An agent's keys do what yours do in the view, except for four things that stay
yours: starting the view's commands with r, answering a dialog that asks first,
typing in a view's fields, and sending your answers. A digit an agent presses
picks a choice in a question as yours would, and nothing reaches the agent until
you press **Send**. When no window shows the tile, such as on another desktop or
in a minimized window, the agent sees nothing and asks you to show it.

## Views on Home

With **Surfaces** on, Home is a desktop like any other. While **Modules** is off,
each built-in tile on Home shows one of Attn's three built-in views: **attn**
(the brand and what's new), **Sessions**, and **Pull requests**. While
**Modules** is on, Home shows the same three screens drawn by modules, and
changing a built-in view does not change them.
[Desktops](desktops.md#the-home-desktop) says how Home moves, what its keys are,
and how to put it back to its default.

With **Modules** off, "Show Sessions in a tile", "Show Pull requests in a tile",
and "Show attn in a tile" in the command palette show one of these views on
another desktop.

## Changing Home

There is no button to change a view. Say what you want to any agent, such as
"add the branch under each session's name". While **Modules** is off, this
includes what Home shows, such as "show only the sessions that need me on Home"
or "hide Pull requests". The agent knows where to start.

- **Change a view.** The agent copies the view, changes the copy, and tries it
  beside itself. Then it saves the copy as the view's next version, and every
  tile showing the view updates at once. Attn refuses a copy with a mistake in
  it, so the view on Home never breaks.
- **Undo a change.** Say "go back". Each change and each undo creates a new
  version, so an undo can be undone too. To return a built-in view to what Attn
  ships and have it follow Attn's updates again, ask for its original.
- **Duplicate a view.** Ask for a copy under a new name, such as "make a
  needs-me view from Sessions". The copy changes on its own, and both can be on
  Home.
- **Keep a view.** A view an agent made for one task is a file beside the agent.
  Ask the agent to keep it, and it becomes a kept view in your profile under a
  name that you can place on Home. A kept view that runs commands runs them on
  the machine the agent kept it from. A kept view can also keep a list of its own,
  such as your to-dos, which you edit in its tile.
- **Rename a view.** Ask for a new name. The view keeps its versions and its
  answers, and its tiles stay where they are.
- **Keep a view in a folder of your own.** A kept view can follow a folder on
  the home's machine, such as one in a git repository. Whenever a file there
  changes, Attn saves the folder as the view's next version, and every tile
  showing it updates. A change with a mistake is not saved: the tile keeps the
  last good version and says what to fix. Each profile keeps its own copy, so
  make the view follow the same folder in each profile and they all update
  together.
- **Hide or show a view.** Hiding removes a view from Home without deleting it.
  Closing its tile does the same.

You can do the same from a shell: `attn view list` lists your views and where
each one is shown, `attn view list sessions` lists the versions of Sessions,
and `attn view restore sessions` undoes its last change.
`attn view follow <view> <folder>` makes a kept view follow a folder,
`attn view reload <view>` saves the folder now, and
`attn view rename <view> <new-name>` renames a view. `attn view --help` lists
every `attn view` command.

Views and their versions belong to the profile, like seeds and desktops, and
live with the garden on the home. One profile's views never show in another.
