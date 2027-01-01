# Desktop flow

In Attn, a desktop is the whole arrangement of agents, shells, seeds and any
other kind of tile that is visible to you.

In desktop flow, Attn shows you all your desktops. You decide which agent
to go to, and you structure your work by how you organize your agents across
desktops.

Think of desktops as macOS Spaces you use to organize your work.

## Turning it on

Desktop flow is the default. If you turned on the queue, run "Turn off the agent
queue" from the command palette (Cmd+Shift+K, Ctrl+Alt+K on Linux), or click the
flow switch ("Switch to desktop flow") in the title bar. The flow you
pick applies to every profile.

## Desktops

You can have as many desktops as you want. The first 9 are one keypress away:
Cmd+1–9 (Ctrl+Shift+1–9 on Linux). Pressing a digit with no desktop behind it
creates one, and pressing the digit of the desktop you're on takes you back to
the previous one. Cmd+G (Ctrl+Shift+G on Linux) shows the current desktop's tiles
small, all at once, with your other desktops above and below.
[The overview](#the-overview) says how it works.

You can also have as many non-numbered desktops as you want. Cmd+K (Ctrl+Shift+K
on Linux) finds any agent or tile on any desktop and takes you to it.

In the desktop sidebar, your current desktop sits inside a raised well and empty
non-current desktops fold into compact dashed pills at the foot of the list.
Drag a tile onto a dashed pill to move it there, or click the pill to open that
desktop. Collapsing the sidebar leaves a thin rail with Home, your desktop chips,
and a single ⚡ chip while agents of the automations queue are open on desktops of their own.

### The Home desktop

Home is a desktop at the top of your desktops. It holds Attn's brand line above
**Sessions**, with **Pull requests** in the next column. Cmd+Shift+H
(Ctrl+Alt+H on Linux), the Home line in the sidebar, and **Home** in the
command palette all take you there. Home has no digit, so Cmd+1 still opens
Desktop 1. You cannot close or rename Home, and it stays when empty. You can
drag Home in the sidebar like any desktop and place tiles on it. **Put Home
back to its default** in the command palette moves Home back to the top with
its three built-in tiles and keeps any other tiles you placed after them. Attn
opens on the desktop you were last on, including Home.

Each built-in tile on Home shows a screen from a built-in
[module](modules.md). You or an agent can fork a built-in module, install your
own copy, and restore Attn's copy at any time.

Home always has island tiles: each tile is rounded, edged with a fine line, and
set apart on the sidebar's background, with no line between the tiles and the
sidebar or the title bar. Your other desktops have flush tiles, edge to edge,
until you choose islands for them under **Tile look** in **Settings →
Appearance**, or with **Tile look: islands** in the command palette. **Tile
look: flush** puts them back. Island tiles show which tile is active by
brightening its edge and dimming the others, so the tile focus style applies
only to flush tiles.

## Tiles

Tiles are the boxes on a desktop. Agents, shells, seeds, markdown files, the
editor, recordings and browsers all appear in a tile.

Cmd+N (Ctrl+Shift+N on Linux) opens a new agent or shell on the current desktop,
and Cmd+T (Ctrl+Shift+T on Linux) starts with **Terminal** picked. Cmd+D (Ctrl+Shift+D
on Linux) opens a shell beside the tile you're looking at, and Cmd+Shift+D
(Ctrl+Alt+D on Linux) opens one below it. On macOS, Cmd+Option+P, or **Browser
page** in the launcher (Option+P), puts you in the address field of the desktop's
browser tile, opening one beside the active tile when the desktop has none. A
desktop has one browser tile.

On macOS, Cmd+Shift-click opens a web link in that tile instead of your default
browser. It works on links in a markdown file, a seed, the Notebook, review prose
or an ask, on Home's pull requests, and in the pull request card under an agent's
title bar. In that card, Cmd+Shift+Enter does the same for the pull request you
picked. In text, you can also right-click a link and choose **Open in browser
tile**. Other clicks open links as before.

On a Mac, browser tiles can run on Chromium instead of WebKit. Turn on **Chromium
browser tiles** in **Settings → Browser**, then restart attn. Chromium adds Chrome
extensions, sites that use your camera or microphone, downloads, developer tools
and a history of the pages you visit, which the address field suggests from.
WebKit and Chromium keep separate sign-ins, so sign in to your sites again, or
copy their logins from Google Chrome in **Settings → Browser**. There you also see
your extensions, and the sites you allowed or blocked from using the camera or
microphone. Chromium runs in developer mode in a profile with extensions.

An extension you add runs in every profile, and each profile keeps its own data for
it, such as its sign-in. To give a profile a list of its own, choose **Own for this
profile** there. The list starts as a copy of the shared one. If you switch back to
**Same as every profile**, attn keeps the profile's own list for next time.

To use an extension's button, press the puzzle icon in the tile's title bar. The
page opens in its own window, with the same sign-ins and the buttons of your
extensions. That window does not download files or use your camera or microphone.

Enter in the address field opens an address, such as `bliss.co`, `localhost:3000` or
`192.168.1.1`, and searches Google for anything else, as Chrome does. To search for
something that looks like an address, start with `?`. To open a one-word host, end it
with `/`.

While you type, a list under the field shows the pages you visited, favorites and
pinned tabs that match. The arrow keys choose one, Enter opens it, and Esc closes
the list and puts the page's address back. When you begin the address of a site you
visit, the field fills in the rest; type on or press Delete to drop it. The row's
**×** removes a page from your history, and so does Shift+Fn+Delete.

attn keeps this history with browser tiles on Chromium, for each profile, on this
Mac only. It leaves out pages an agent opens or drives, pages that fail to load, and
addresses that look like they hold a sign-in code. Nothing you type is sent anywhere
before you press Enter. To clear the history, open **Settings → Browser**.

In the browser tile's page, links open as in Safari. A click follows the link.
Cmd+click or a middle-click opens it in a new tab behind the page, and
Cmd+Shift+click opens it in your default browser. A link that asks for a new
window loads in the tile, or from a pinned tab in another tab. If an embedded frame of a web page asks for the new
window, it opens in a new tab behind the page, and a tile that already holds 32
tabs ignores it.

To open an empty tab, press Cmd+T while the browser tile has the keyboard, or
click **+** in its header, then type an address. Anywhere else, Cmd+T opens a
terminal. You can give each its own key in the shortcut editor, as **New browser
tab** and **New terminal on this desktop**.

To find text in the page, press Cmd+F while the browser tile has the keyboard, or
click the magnifying glass in its header. The page marks every match, and the field
shows which one you are at, such as "3 of 12". Enter or Cmd+G goes to the next
match, and Shift+Enter or Cmd+Shift+G to the previous one. Esc closes the field and
puts you back in the page. A page that has its own Cmd+F, such as Google Docs, keeps
it; use the magnifying glass there. Each tab has its own field, which closes when
the tab goes to another page. attn does not keep what you search for. Unless
browser tiles run on Chromium, each new search starts at the top of the page. The
field then shows only a count, such as "12 matches", when you search again from
inside a frame of another site, and "1000+ matches" when there are more than 1,000.

Once the tile has more than one tab, or one pinned tab, a strip of tabs shows
above the page. Click a tab to show it, or press Cmd+Shift+[ and Cmd+Shift+] for
the previous and next tab. Cmd+W closes the tab you see, and closes the tile once
one unpinned tab is left. To close an unpinned tab with the mouse, middle-click it
or click its ×, which shows on the tab you see and on another while the pointer is
over it.

To bring back the tab you closed last, press Cmd+Shift+T while the browser tile has
the keyboard, and press it again for the one before. Anywhere else, Cmd+Shift+T opens
the garden. To reopen from there, choose **Reopen closed tab** in the command
palette, for instance after you closed the last tab and its tile with it. A tab
returns to its old place and shows. When its tile is gone, it joins the browser tile
you are in or the one on this desktop, and otherwise opens a new one. A browser tile
you closed counts as one close: its tabs come back together, with their pins and
names, by the same rule. attn remembers your last ten closes in each profile until it
quits, and keeps them on this Mac, out of agents' sight. It does not remember an
empty tab, a page's back and forward history, or tabs that go when you close a whole
desktop.

With more than one tab, the sidebar lists them under the browser's row, with the
one you see marked. Click one to show it, or close it as in the strip. The arrow
at the start of the browser's row hides the list and brings it back, for that
tile only, and attn remembers your choice on this machine. While the list is
hidden, the row shows how many tabs there are, and a dot when something is unread
in any of them.

To go to a tab on any desktop of the profile, press Cmd+K and type part of its
name, its page's title or its address. While a page has the keyboard, Cmd+K is the
page's own, as in Slack, so click outside the page first. A renamed tab shows its
page's title beside its name.

To keep a page, such as your mail, pin its tab: click the pin on the tab, or in
the tile's header while there is one tab, or press Cmd+Option+Shift+P. While you
see a pinned tab, a link from a session, a document or an agent opens in another
tab, and the next one reuses it. A link that you or an agent clicks inside the
pinned page can still replace that page, unless it asks for a new window. Cmd+W
and a middle-click leave the tab open. Closing the tile closes it.

To give a pinned tab a name of your own, right-click it and choose **Rename**, or
double-click it. Any text works, and an emoji alone makes the tab as small as a
button. Enter saves the name, as does moving to another field, tab or page, and
Esc leaves it as it was. To go back to the page's title, save an empty name. Rest the
pointer on the tab to read the page's title and address. A renamed tab shows its
pin in the corner; to unpin it, use the right-click menu, which also drops the
name.

A pinned tab shows what its page says is unread, in the strip and in the sidebar:
the number when the page gives one, and a dot when it does not. attn reads this only
from the page's title, such as `(3) Messages`, `Inbox (3) - you@example.com - Gmail` or
the titles of Slack and Telegram, so a site that shows it only in its icon gets no
mark. The mark goes when the title stops saying that something is unread, which
Gmail's also does while you read one mail. Telegram's title flashes instead, so its
mark goes when you open the tab. A tab whose page is not loaded, such as one you have
not opened since attn started, shows what its title last said.

To keep a page one click away, press the star in the tile's header. The page
joins a bar of favorites under the address, in every browser tile of the profile.
Click a favorite to open it in the tab you see, or in another tab when that one
is pinned. Cmd+click opens it in a new tab behind the page. Right-click a
favorite to rename it as you would a pinned tab, or to remove it. You can also
remove it with the star on its page or, if you have not renamed it, the × on it
in the bar. A favorite is only a shortcut: to keep a page from being replaced,
pin its tab.

Agents that use the browser can act as you on every site you are signed in to.
They act on the tab you see, also when it is pinned, and while that one is empty
on the page you saw before it, or on one they opened since. attn refuses their back
and forward commands on a pinned tab, but what they click or run in its page can
still take it elsewhere. While you see a pinned tab, a page they open goes to
another tab. The tabs come back, with the same one shown, after you quit and after
you move two desktops away from the tile's and back. An empty tab does not come
back. A tab that comes back loads when you first show it.

Drag a tile by its header to rearrange it on the desktop. Drag it over a
desktop in the sidebar to switch to that desktop and drop it there. To stack a
tile under another with keys, use Arrange mode, described below.

In a markdown tile or a seed tile, Cmd+F (Ctrl+Shift+F on Linux) finds text in
the document, or in the seed's plan. Enter and Shift+Enter step to the next and
previous match, and Esc closes the find bar. In a markdown tile, Esc while the
editor has a selection collapses it first; a second Esc blurs the editor back
to document reading.

In markdown files, notes, seeds, asks and reviews, tables, pictures, diagrams
and code blocks take the whole tile. To hold them to a width, pick **Wide
blocks** in **Settings → Appearance**: Narrow, Medium, Wide or Full, or type a
width from 320 to 4000 points.
`attn settings set document_block_width medium` does the same. It applies at
once, while you read and while you edit. These blocks are never narrower than
the text, and a small picture keeps its own size.

While you edit a code or Mermaid block, a line longer than the block stays on
one line: scroll the block sideways, or drag the bar at its bottom.

To read documents with vim keys, turn on **Read documents with vim keys** in
**Settings → Appearance**, or run "Turn on vim keys for documents" from the
command palette, or `attn settings set vim_mode_enabled true`. It is off by
default. Then, in an unfocused markdown tile or seed tile that has the keyboard, j and k scroll
a line, Ctrl+D and Ctrl+U scroll half a page, gg and G go to the top and the
bottom, and ]] and [[ go to the next and previous heading, a seed's sections
included. / opens the find bar (Enter hands the keyboard back so n and N step
through its matches), and i in a markdown tile focuses the editor to start
typing (Esc returns to reading keys). In a seed
tile, Esc closes the find bar first; with the bar closed, Esc goes up to the
seed's plot. The keys never reach a terminal, a text field, a focused markdown
editor, or a browser page; in read-only seed and review prose, selecting text
and typing still starts a comment. A review document takes vim
keys whether or not this is on; see [Code review](code-review.md).

With the same setting on, h, j, k and l move like ←, ↓, ↑ and → in lists that
take no typing: a pinned agent chain, pull requests or seeds card, the
overview, Arrange mode and the profile switcher. A list whose hint shows its
arrows shows the letters too. On a
closed agent in the agent chain, l moves instead of opening its ledger row.

The garden splits these keys between its list and the seed it shows. In the
list, j, k, gg and G walk the rows and / goes to the search. Fullscreen, with
the seed beside the list, Ctrl+D and Ctrl+U scroll the open seed from the list, and l
or Enter on the open seed's row moves the keys into the seed, as a click on it
does. There the reading keys and Cmd+F work as in a tile, and h or Esc goes back
to the row once the find bar is closed. In the side drawer, the reading keys act on the
seed as soon as you open one, until you search again.

Cmd+Option+arrows (Ctrl+Shift+arrows on Linux) move between tiles. At the edge of
a desktop, they move to the next desktop, and on an empty desktop they move
straight on from its launcher. Cmd+[ and Cmd+] (Ctrl+Shift+[ and ] on Linux) move
back and forward through the tiles you've looked at.

When a desktop gets crowded:

- Zoom, Cmd+Shift+Z (Ctrl+Alt+Z on Linux), gives the active tile most of the
  space and dims the others.
- Focus, Cmd+Shift+Enter (Ctrl+Alt+Enter on Linux), shows only the active tile.
  Esc or the same keys bring the rest back.

On macOS, a tile can also have a window of its own. Cmd+Shift+O, the pop-out
button in the tile's header, or "Pop out tile" in the palette moves the active
tile into its own window, and the tile keeps its place on its desktop. The same
keys, or closing the window, bring it back. A popped-out tile returns to its
window and saved position when Attn restarts. Showing a popped-out tile from
another desktop leaves the main window where it is. What you open from an
agent's or a seed's id in a popped-out terminal shows in the main window, which
comes to the front.

### Opening files and editors

Configure how Attn opens files in **Settings → Files and locations**:

- **Editor** (`editor_executable`): sets the command Attn runs on this machine
  for **Open in editor** and for **Run editor in a terminal**. Leave it empty to
  fall back to `$EDITOR`, then `$VISUAL`.
- **Run editor in a terminal** (`editor_in_terminal_enabled`, off by default):
  for terminal editors such as `nvim`. When on, Cmd-clicking (Ctrl-clicking on
  Linux) a text file in a terminal opens your editor in a new terminal beside
  yours, at the line the path gives. **Open in editor** starts your editor on
  the agent's folder. Markdown still opens in Attn.
- **Open files agents send you** (`open_sent_files_enabled`, on by default):
  when an agent hands you a Markdown file with its send-file tool, Attn opens it
  as a live-reloading tile beside the agent's terminal. Attn ignores file types
  it cannot show.
- **Opening files** (`file_openers`, per profile): shows what opens each kind of
  file when you click a link to it, including files on an outpost, and lets you
  change it where there is a second choice:

  | Kind | Opens in | Second choice |
  |---|---|---|
  | Markdown | A formatted page | Attn's editor |
  | Plain text (`.txt`, `.text`) | Attn's editor | The system app |
  | Code and data | Attn's editor | None |
  | Pictures | Attn's gallery | The system app |
  | Documents (`.pdf`, `.rst`) | The system app | None |
  | Videos | On the Mac, Attn's player. `.webm` files, and every video on Linux, open in the system app | On the Mac, the system app, except for `.webm` |
  | Any other file | Attn shows it in its folder | None |

  The system app is the one your computer uses for that kind of file. A file type
  that one of your own modules opens has a row of its own. If the module you
  chose is gone, the row says so and shows what opens those files instead.

  `attn open` uses a module or Attn's player where one opens the file, and Attn's
  editor where you chose it in place of something else. It shows any other file,
  up to 1 MiB, as a Markdown page.

### Recordings

On the Mac, a link to an MP4, MOV, or M4V file plays in Attn's built-in Video
module. A link in an ask plays beside the question. Any other link plays in a
tile, beside the tile with the link. The recording can be on the Mac or on an
outpost, and it starts before all of it has arrived.

A link that ends in `#t=` and a number of seconds starts there: `demo.mp4#t=450`
starts at 7:30.

On the Mac, `attn open demo.mp4` opens a recording in a tile, paused at its
first frame.

| Key | What it does |
|---|---|
| Space | Plays or pauses |
| ← and → | Move 5 seconds back or forward |
| `,` and `.` | Pause, and move one frame back or forward |
| `[` and `]` | Play slower or faster, from 0.25× to 2× |
| `f` | Fills the window, and leaves it again, as Esc does |

A recording pauses while you can't see it, and plays on when you see it again. A
`.webm` file always opens in the system app. On Linux, every recording opens in
the system app.

### The Board

The Board is a tile where you and your agents draw on the same diagram. Turn on
**Board** in **Settings → Experimental**, then press Cmd+Option+B
(Ctrl+Shift+B on Linux) to open or make a board in the command palette.

The list shows your boards first, the last one opened at the top, with
**New board** at the bottom. Type to filter your boards, and press Enter to open
the highlighted match. To make a board with the name you typed, pick **New board**
at the bottom. When no board matches, **New board** is the only row left and
Enter makes it. A board opens in the Board's tile on this desktop, or in a new
tile beside the one you are on.

To go straight to a new board, run **New board** from the command palette, or
choose **Board** in the launcher (Cmd+N then Option+B on macOS, or Ctrl+Shift+N
then Alt+B on Linux). Type a name if you want one, and press Enter. The command
palette lists both as **Open a board** and **New board**.

Your boards are in the Notebook too, in the pane beside its notes (Cmd+\ shows
or hides it, Ctrl+Shift+\ on Linux). **Boards** lists them by last use, with
**New board** on top. Point at a board to rename or delete it. The Notebook's
search finds boards by name too.

Draw boxes, ellipses, arrows, text and pen strokes from the toolbar. An arrow
that starts or ends on a box stays attached when the box moves. The board's name
in the corner opens the menu to switch, make, rename or delete a board, and to
choose how wobbly its lines are.

Deleting a board removes all its pages, and you can't undo it. Attn asks first and
says how many pages go. If the board is open on another screen, that screen says it
was deleted and keeps nothing more that is drawn there.

A board can have several pages. Press **+** beside the board's name to add one,
and the arrows there, or `[` and `]`, to turn them. The same menu sets whether
its pages are open space or white sheets of paper, and removes an empty page.
When a page holds more than the Board can draw at once, the corner says so: zoom
in to see the rest, or go on with a new page.

To ask for a change, pick an agent at the bottom, write a line and press Return.
The agent gets your message, a picture of the page you see and the names of the
items you selected. What the agent draws appears on the board and glows for a moment.
You can keep drawing meanwhile. If you both change the same item, the last change
wins. When the agent changes a box that you are writing in, the Board shows what it
wrote, and `u` brings that back after yours replaced it. When the agent erases
that box, your words bring it back.

| Key | What it does |
|---|---|
| `v`, `r`, `o`, `a`, `p`, `e`, `t` | Select, box, ellipse, arrow, pen, eraser, text |
| `a` with two items selected | Joins them with an arrow |
| Arrow keys or `h` `j` `k` `l` | Move what is selected, or the view |
| Return or `i` | Writes in the selected item |
| `x` or Delete | Erases what is selected |
| `u`, Shift+`u` | Undoes and redoes your own changes |
| `1` to `6`, `f` | Color, fill |
| `+`, `-`, `0` | Zoom in, zoom out, show everything |
| `[`, `]` | Page before, page after |
| `s` | Goes to the message field |

Your drawings stay when you turn **Board** off. You can also [draw on the Board in
the phone app](phone-app.md#draw-on-the-board).

## Moving tiles and naming desktops

Cmd+Option+1–9 (Ctrl+Alt+1–9 on Linux) moves the active tile to that desktop and
takes you with it. Add Shift to send it away and stay where you are.

To pick the desktop from a list, run "Move to desktop…" from the command
palette, press the "Move to desktop" button that shows when you hover a tile's
row in the sidebar, or choose "Move to desktop…" in an agent row's actions menu.
Type to filter the desktops, or choose "New desktop", and attn takes you there
with the tile. You can also drag any row under a desktop in the sidebar, an
agent's or a markdown, browser, seed or editor tile's, onto another desktop.

When an agent has delegated work, its delegates can move with it: run "Move with
delegates to…" from the command palette, or hold Option (Alt on Linux) when you
drop the agent on a desktop in the sidebar.

You can also ask an agent to sort your desktops. An agent can move itself, its
delegates and any shell to another desktop. It can move another tile, such as a
seed, only off a desktop that shows the agent or one of its delegates. It can
name that desktop, or take the name away. The Chief can move any tile, and name
any desktop except Home. You stay on the desktop you are on. From a terminal, the
commands are `attn tile move` and `attn desktop rename`.

A delegate opens at the end of the row on the desktop of the agent that started
it, unless you ask for another desktop ("put it on desktop 7").

## The row and the shelf

A desktop is one row of columns, left to right. A column is one tile, or a stack of tiles one above the other. The window shows as many neighbouring columns as fit at a width you can read. The others wait off screen.

The shelf, in the window's title bar, lists every column in row order. It shows on every desktop with more than one tile, and not on Home or while a tile is focused with its agent.

- **Entry.** One column. The frame runs around the entries of the columns on screen, and the column you are in is filled.
- **Needs you.** An agent that waits for you or needs approval, or a document that arrived off screen, has a filled mark behind its icon. A working agent's mark is fainter.
- **Stack.** A stack's entry is a pill that shows the tile you used last. The dots on its top edge are the tiles above that one, and the dots on its bottom edge are the tiles below it. A dot becomes a dash when its tile needs you.
- **Bot.** A bot has its own picture in place of an icon. Three dots on the picture: the bot is busy. A glow around it: a worker or a routine runs for the bot. A number: messages you have not read. A pink **?**: the bot, or an agent that works for it, waits for your answer. A small coloured dot: another state, such as a tool call that waits for your approval or a run that failed. The peek (see **Peeking**), the overview and the agents in the command palette (Cmd+K, Ctrl+Shift+K on Linux) show the picture and signs too, but the palette has a word in place of the small dot. A tile's header in the overview has the plain picture.
- **Count.** When the title bar has no room for every entry, the ones farthest from the screen fold into `‹ 3` or `3 ›` at the row's ends. An entry that needs you folds last. When one does fold, its count shows its mark. Click a count to open the overview, which shows every column. Entries on screen never fold. Their names get shorter instead.

A click on an entry goes to the tile you used last in its column, as **Going to a tile** describes. A click on the entry of the column you are in opens the overview.

The window's title bar is one toolbar, so tiles and the sidebar list get the height the title bar and the sidebar's header took. From left to right, beside the window buttons, it holds New, Commands, the flow switch, the sidebar toggle and notifications. The shelf comes next, starting where the tiles start. On the right are the garden, the Notebook, the Ledger, automations, asks and the profile selector. Drag the empty parts of the toolbar to move the window, and double-click them to zoom it. While the Notebook, the Ledger, the full Garden or a dialog is open, the toolbar's controls are dimmed until you close it, and you can still drag the toolbar. With the queue sidebar collapsed, the queue bar's waiting pill, automation runs and desktop chips sit in the toolbar too. When they don't all fit, the desktop chips shrink to the current desktop and a +N chip that opens the desktop overview, and automation runs leave the bar until there is room again. While a tile is focused with its agent, the toolbar stays empty, so the window can still be moved. On Linux, the toolbar sits under the native title bar.

### Keys

| Action | macOS | Linux |
|---|---|---|
| Move along the row, and slide the row at the screen's edge. Past the row's end, go to the previous or next desktop. | Cmd+Option+Left, Right | Ctrl+Shift+Left, Right |
| Carry the active column past its neighbour | Cmd+Option+Shift+Left, Right | Ctrl+Alt+Shift+Left, Right |
| Send the active tile to the shelf | Cmd+Option+Shift+Up | Ctrl+Alt+Shift+Up |
| Share the active tile's stack evenly again | Cmd+Option+0 | Ctrl+Alt+0 |
| Show fewer, wider tiles or more, narrower tiles | Cmd+Option+-, Cmd+Option+= | Ctrl+Alt+-, Ctrl+Alt+= |
| Widen or narrow the open sidebar | Cmd+Option+], Cmd+Option+[ | Ctrl+Alt+], Ctrl+Alt+[ |

The command palette offers these actions too.

On Ubuntu 24.04, GNOME's default keys move a window between workspaces with Ctrl+Alt+Shift+arrows, so carry and send never reach Attn there. To use them, run the commands from the palette, rebind them in Attn (Cmd+/ on macOS, Ctrl+Shift+/ on Linux, then **Edit shortcuts**), or change GNOME's keys.

### The overview

Cmd+G (Ctrl+Shift+G on Linux) shows the whole row small, on one line or several, with your other desktops as strips above and below it. The **overview** action in the sidebar (in the **Desktops** heading in desktop flow, or at the foot of the queue sidebar), a +N desktop chip, the palette, a count on the shelf, and the entry of the column you are in open it too. The overview omits non-current unnumbered desktops that hold only agents of the [automations queue](queue.md#the-automations-queue), empty ephemeral launch desktops, and empty unnumbered crew launch desktops so your own desktops stay clear, while still opening on an automation desktop if you are viewing one. Nothing moves while you look: no tile slides and no terminal changes size.

A terminal shows its text. A terminal that has not been on screen shows the text it had when the overview opened, or its icon and title when there is none to show. A document or a seed on this desktop shows its body. Browser tiles and other kinds show their icon and title. The bar under a column says the column is on screen. A tile that needs you has an outline and a word in its state's color, and when its agent has an open ask, a line below the row shows the question. The tile with the heavy outline has the highlight. The highlight starts on the tile you are in, and moving it does not move the row.

| Key | What it does |
|---|---|
| Left, Right | Move the highlight along the row |
| Up, Down | Move the highlight in a stack, and past its end show the desktop above or below |
| Enter | Go to the highlighted tile |
| Shift+Enter | Send the tile you came from to the desktop shown |
| 1–9 | Go to that desktop |
| Esc, or the key that opened it | Go back to where you were, as a click on the shelf's current entry or on the background does |

The keys that move between tiles also move the highlight. A click on a tile, or on its line below the row, goes to the tile. A click on a desktop's strip shows that desktop, and the **New desktop** strip makes one. In a small window the strips and lines scroll, and the row keeps its room. The shelf shows the row of the desktop shown, and its current entry follows the highlight. While that is another desktop, hovering the shelf shows no peek and no width control.

You can also have it open while you hold the keys that move between tiles. Turn that on in **Settings → Appearance**, or with `attn settings set hold_opens_overview_enabled true`. It is off by default. Then hold Cmd+Option (Ctrl+Shift on Linux) and press the arrows. A step to a tile on screen only moves you, however long you hold. A step to a tile off screen, after another step in the same hold, opens the overview on that tile, and the row stays where it is. A first step off screen moves you, and the overview opens if you keep the modifiers down for a fifth of a second or step off screen again. The arrows then move the highlight along the row and in a stack, and letting go of a modifier goes to the highlighted tile. A click on the background, or Esc on Linux, goes back to the tile you left the screen from. A step that takes you to another desktop opens nothing. Opened this way, the overview shows only this desktop.

### How tiles move

- **Opening a tile.** Cmd+D, Cmd+N and Cmd+T (Ctrl+Shift+D, N and T on Linux) open beside the active column and take focus, even when the row is full. A tile on the far side leaves the screen. Cmd+Shift+D (Ctrl+Alt+D on Linux) opens a shell below the active tile, in the same column, and Cmd+Shift+N (Ctrl+Alt+N on Linux) does the same for a new session. A stack takes any number of tiles, and they share the column's height.
- **What agents open.** A terminal an agent starts goes to the row's end and takes no focus. It shows if there is room. If not, its entry on the shelf flashes and your screen stays as it is. `attn terminal open --down` still stacks the terminal below the agent. A document or browser tile an agent opens goes beside that agent and takes no focus. It slides into view when the active tile can stay on screen. Otherwise its entry shows that it needs you, and Cmd+J (Ctrl+Shift+J on Linux) goes to it first. Closing the document puts your screen back. An agent that opens a tile already off screen gets the same treatment. A browser tile off screen keeps its page loaded, and the agent can go on driving it without changing your screen.
- **Going to a tile.** Cmd+J (Ctrl+Shift+J on Linux), moving on to the next waiting agent, queue steps, a click on a shelf entry, a sidebar click, the palette, and Cmd+[ and Cmd+] (Ctrl+Shift+[ and ] on Linux) move you, not your tiles: the row slides to show the tile and focuses it, and its order stays as it was. A tile on another desktop switches desktop and reorders nothing. On macOS, while you are typing in a browser tile's page, Cmd+[ and Cmd+] go back and forward in the page instead, as in a browser, and Cmd+=, Cmd+- and Cmd+0 zoom the page rather than Attn's text. Click outside the page to get the tile keys back. In the fullscreen Notebook and in folder editor tiles, Cmd+[ and Cmd+] (Ctrl+Shift+[ and Ctrl+Shift+] on Linux) walk that surface's note history first (falling through to tile history when an editor tile's note history is empty). Single-file markdown tiles open followed links in a new tile so the open file stays put.
- **Closing a tile.** Attn goes back to the tile you used most recently, and the row slides to show it if it is off screen.
- **Sending to the shelf.** A stacked tile leaves its stack for the row's end. A single tile moves past the screen's far side. If nothing else is off screen, the tile stays off screen although it would fit. It comes back with its entry, Cmd+J (Ctrl+Shift+J on Linux) or an app restart.
- **Peeking.** Hover the entry of a column off screen to read its terminal's latest text. A stack's entry shows the tile you used last: hover a dot to read that dot's tile instead. Type in the box and press Enter to reply without moving anything. The panel's Open button goes to the tile.
- **Stack heights.** Drag the divider between two stacked tiles to share the column's height between them. It stops where the shorter tile still shows its header, so its title, Focus and close stay in reach. Esc cancels the drag. To share a stack evenly again, double-click one of its dividers to clear the heights beside it, or press Cmd+Option+0 (Ctrl+Alt+0 on Linux) or run "Equalize stacked tiles" from the palette to clear every height in the active tile's stack.
- **Arrange mode.** Press Cmd+Option+M (Ctrl+Alt+M on Linux) or run "Arrange tiles" from the palette to arrange tiles with plain keys. The active tile gets a dashed outline, the other tiles dim, and a bar at the window's foot lists the keys. While the mode is on, no key reaches a terminal. The Up and Down arrows move the active tile up and down its stack, trading places with the tile beside it, and every tile keeps its height. At the stack's end, or alone in its column, the tile only nudges toward that edge. "Move tile up in stack" and "Move tile down in stack" in the palette do the same without the mode. Shift with an arrow resizes the active tile one step, as dragging its divider would: Shift+Down makes it taller and Shift+Up shorter by an eighth of its column, and Shift+Right makes it wider and Shift+Left narrower by ten character columns. The bottom tile of a stack grows from its upper edge. A step stops where every tile in the stack keeps its header and every column its narrowest width, and past that the tile only nudges. "Make tile taller", "Make tile shorter", "Make tile wider" and "Make tile narrower" in the palette do the same without the mode. The Left and Right arrows take a stacked tile out of its stack into its own column on that side, and stack a tile that is alone in its column at the bottom of the column on that side, so pressing the same arrow again walks the tile across the row. At the row's end the tile only nudges. "Stack into the left column", "Stack into the right column" and "Unstack tile" in the palette do the same without the mode. Press A to fold the active tile's stack as an accordion: the tile you use keeps the stack's height and every other tile folds to one line with its title, so going to a folded tile, with the keys that move between tiles, a click on its line, or Cmd+J (Ctrl+Shift+J on Linux) to a waiting agent, opens it and folds the rest. A waiting agent's dot glows on its folded line, and the tile stays folded until you go to it. The stack has no dividers while it folds, and it stays folded after you leave the mode, as tiles move in and out of it, and through restarts, until A again, "Accordion stack" in the palette, or equalizing the stack unfolds it. A tile left alone in its column keeps the setting, so the column folds again once it is a stack. Press 0 to share the active tile's stack evenly. The keys that move between tiles, and a click on a tile's header, choose another tile and keep the mode on. Esc, Return, the same chord, a click in a terminal, another desktop or another window ends it.
- **Motion.** Tiles move on one spring. A browser tile snaps into place and keeps its page when it returns to the screen. With **Reduce motion** on in your system settings, nothing animates.

### Widths

A tile never gets narrower than its desktop's narrowest width. Every desktop starts at the default, 66 terminal character columns unless you set another in **Settings → Appearance** or with `attn settings set narrowest_tile_cols <number>`. Cmd+Option+- and Cmd+Option+= (Ctrl+Alt+- and Ctrl+Alt+= on Linux) give the current desktop a width of its own, so one desktop can show three tiles across and another two. They step through 57, 66, 76, 86, 100, 120 and 150 until one tile fewer or one tile more fits, and a label lists the tile counts this window can reach with the current one highlighted. Hovering the frame on the shelf shows the same control, with the desktop's width in columns. A desktop keeps its own width across restarts, and changing the default no longer changes it. On such a desktop the palette offers "Use the default tile width", which makes it follow the default again. A new desktop starts at the default.

When no step fits another tile, a message gives the width it tried and what would make room: closing the sidebar, or a narrower default than 57 set in Settings or with the command. When a dragged width is what keeps a tile off the screen, Cmd+Option+= also clears the dragged widths of the tiles that end up on screen, and the label says so.

Drag the divider between two columns to give them the widths you want, and the other columns share the rest. A drag past the narrowest width moves the far column off screen, and dragging back restores it. Esc cancels the drag. To clear the widths beside one divider, double-click it. To clear every dragged width on the desktop, run "Clear dragged widths" from the palette. A dragged width remembers the room for tiles it was dragged at. With less room, such as on a smaller display or with the sidebar wider, it gives way, so the row shows the tiles the narrowest width allows. Attn keeps the width, and it comes back when the room does. A width saved before attn remembered the room gives way only when it is wider than all the room.

The open sidebar has one width, in desktop flow and queue flow and on every profile. Drag its right edge to change it. The tiles hold still during the drag and fit once when you release, so running agents resize only once. Esc, leaving the window or collapsing the sidebar cancels the drag. Cmd+Option+] and Cmd+Option+[ (Ctrl+Alt+] and [ on Linux) step the width by 40 pixels, and so do "Widen the sidebar" and "Narrow the sidebar" in the palette. To type a width, use **Settings → Appearance** or `attn settings set sidebar_width <pixels>`.

On a Mac, Option shortcuts go by key position, so a keyboard that isn't US English keeps every one of them. On a Swedish keyboard, Option+8 types `[`, yet Cmd+Option+8 moves a tile to desktop 8. Cmd+Option+[ is the key to the right of P, Å.

The width runs from 200 to 600 pixels, and tiles always keep at least 480 pixels, so an 800-pixel window shows at most 320. A wider saved width comes back when the window grows. A label shows the width during a drag and after a step, and Attn shows the limit when a step can't go further. A wider sidebar leaves less room, so fewer tiles may fit.

To go back to the default of 240 pixels, double-click the edge, run "Reset sidebar width", click **Use default** in Settings, or run `attn settings set sidebar_width ""`. The width survives a restart. Whether the sidebar is collapsed does not.

### Drags

Drag the entry of a column that is off screen. The entries of columns on screen do not drag.

- Drop an entry on a tile's center to swap the two columns.
- Drop an entry on a tile's edge to place its column beside the tile, or on the top or bottom edge to stack it there.
- Drop an entry between other off-screen entries to reorder the row. Focus stays where it is.
- Drop an entry on a desktop in the sidebar to move its whole column there and go with it.
- Drop a tile beside an off-screen entry to bring the two together: the tile moves to that side of the entry's column, both come on screen, and the tile takes focus. When a dragged width of either one keeps the two apart, that width is cleared. When two tiles at the narrowest width do not fit side by side, the tile shows alone and a message gives the numbers. On a count, the tile goes to that end of the row: before its first column or after its last. A stacked tile leaves its stack and becomes a column of its own.

Esc cancels any of these drags.

## Appearance

Adjust text size and on-screen ID labels in **Settings → Appearance**:

- **Text size — App** (`uiScale`): scales text across the whole interface, including terminals, from 70% to 150% (`0.7` to `1.5`, default `1`). You can also adjust it with Cmd+= and Cmd+- (Ctrl+Shift+= and Ctrl+Shift+- on Linux). Press **Reset** to return to 100%.
- **Text size — The garden** (`gardenScale`): scales seeds, plots, and their logs independently of the rest of the app. It matches the app size until you change it. Press **Match app** to follow the app size again.
- **ID labels** (`id_labels`): controls how agent and seed IDs on screen look while you hold Cmd+L (Ctrl+Shift+L on Linux). **Lantern** (`lantern`, default) highlights each ID and lists them all in a corner. **Name in place** (`name`) writes each name over its ID.

## Profiles

A profile keeps its own desktops, agents, Chief, crew, automations, and garden,
separate from other profiles. For example, you might have one profile for work
and one for personal projects. Nothing can move between profiles.

Each profile also has its own Notebook folder (`notebook.root`), set in
**Settings → Files and locations** or with `attn settings set notebook.root
<folder>`. It holds your dated journals, knowledge base, and seed files as plain
Markdown synced with outposts. Changing the folder points Attn at the new path
without moving existing notes, so move or sync them yourself to bring them
along. Profiles that leave the setting blank share the default folder,
`~/attn-notebook` (separate per instance), and see each other's notes. Attn
refuses a folder inside Attn's data folder, or inside or around another
profile's folder or the default folder. A new crew member's home lives in its
profile's Notebook folder, under `crew/`.

Cmd+Shift+U (Ctrl+Alt+U on Linux) switches profiles the way Cmd+Tab switches
apps. Keep Cmd+Shift held and the list stays open with the next profile
highlighted. Each further U moves to the next one, wrapping after the last, and
letting go switches to the highlighted profile. Escape cancels.

The profile pill in the title bar opens the same list and keeps it open. Pick a
profile to switch to it. N creates a profile and switches to it, R renames the
highlighted one, and Delete or Backspace deletes it after you confirm. You can
delete only an empty profile.

### Instructions for a profile

Your general file, such as `~/.claude/CLAUDE.md` or `~/.codex/AGENTS.md`, reaches
your agents in every profile. To tell the agents of one profile something more,
switch to it and open **Settings → Profiles**. Under **Instructions**, pick **Own
for this profile** and write the text. Every agent Attn starts in that profile
gets it: terminals, chats, delegates, the Chief and crew, automations and bots,
also on an outpost. A plugin harness gets it only when its adapter declares
`launch_instructions`.
Agents in other profiles are not given it.

The text adds to your general file, and agents are told that it wins where the
two conflict. What you wrote for one agent, such as a charter or a bot's
instructions, wins over it. A repository's own `AGENTS.md` or `CLAUDE.md` applies
as usual. **Same as every profile** stops giving agents the text and keeps it for
later.

The text is a Markdown file, `profiles/<profile id>/INSTRUCTIONS.md` in the
profile's Notebook folder. Edit it in Settings or in any editor, or ask an agent
to change it. Settings shows its path, and `attn settings get
profile.instructions.file --profile <name>` prints it. In a Notebook folder that
profiles share, agents of the other profiles can open the file. After you change
the Notebook folder, move the file there yourself.

New agents get a change when they start. An agent that already runs gets it
later, or not at all:

| Running agent | Gets a change |
|---|---|
| Chat | With your next message |
| Claude terminal | When you reload or resume it |
| Codex terminal | At the first compaction after you reload or resume it |
| OpenCode terminal | Never. Start a new conversation |

A Codex or OpenCode chat that already had the text keeps that copy in its
conversation after you switch back or empty the file. Start a new chat to drop it.

Attn gives agents the first 8 KB, up to the last whole line. An agent with a
longer text is told that the rest is in the file.

## Details

<details>
<summary>Why did my desktop disappear?</summary>

An empty desktop closes on its own 30 seconds after you leave it. Attn never closes the desktop you're on. It also keeps any desktop you named yourself, any numbered launch desktop, any launch desktop shared by several items, and any launch desktop with a custom name. A default unnumbered launch desktop created for a single crew member or automation closes 30 seconds after its last session ends and you leave it, then reappears on the next session. To keep an empty desktop around, give it a name with the pencil on its sidebar row. A numbered desktop that closed this way comes back when you press its digit, or when an agent that was last on it resumes.
</details>

<details>
<summary>What happens to my agents when I close a desktop?</summary>

Closing a desktop closes every agent and shell on it, and their sessions wait in the ledger for you to resume. A bot's worker is the exception: it keeps running, as it also does when you close only its tile. A worker is an agent that a bot, or another worker of that bot, started. Attn asks first unless the desktop is empty, and it won't close your only desktop. Cmd+W (Ctrl+Shift+W on Linux) on an empty desktop closes it too. Attn refuses to close a desktop that holds the Chief or a crew member in session, and lists them so you can move them to another desktop first. [The Chief](chief.md) says how to close the Chief. A crew member's session closes only when that member files its letter. When you close the desktop you're on, you land on the one above it in the sidebar, or the one below when it was at the top.
</details>

<details>
<summary>Where does an agent open when I resume it?</summary>

Resuming a closed session from the ledger opens the agent on the desktop it was last on. If that desktop is gone and had a digit, Attn recreates the desktop with that digit. If it had no digit, Attn opens the agent on the desktop you're on.
</details>

<details>
<summary>Why does a desktop have no number?</summary>

A new desktop takes the lowest free digit from 1 to 9, and gets none only when all nine are taken or when Attn makes it for a crew member or automation. An unnamed desktop without a digit reads "Desktop 10", "Desktop 11" and so on, in sidebar order, and you reach it from the desktop overview (Cmd+G, Ctrl+Shift+G on Linux) or its "Go to" command in the command palette. In desktop flow, Cmd+Up and Cmd+Down (Ctrl+Shift+PageUp and Ctrl+Shift+PageDown on Linux) also move you through all your desktops in sidebar order and wrap around. A desktop's digit never changes, so to put work on a digit, move its tiles there with Cmd+Option+digit (Ctrl+Alt+digit on Linux).
</details>

<details>
<summary>Why is there a desktop named after my crew member or automation?</summary>

Each crew member and automation starts its sessions on a launch desktop. By default, that launch desktop is an unnumbered desktop named after the member or automation, created when its first session starts rather than when you add the item. When its last session ends and you leave that desktop, Attn removes the empty desktop 30 seconds later, and recreates it on the next session. If you pick a numbered desktop, share one desktop between items, or give it a custom name with the **Desktop** field in the member's launch settings or in the automation's form, that desktop stays even when empty. If you close a launch desktop by hand, the next session creates it again, on its digit if it had one and otherwise as a new desktop named after the member or automation.
</details>

<details>
<summary>Why didn't pressing my desktop's digit take me back?</summary>

Pressing the digit of the desktop you're on takes you back only while you're looking at that desktop, and from Home it opens the desktop instead. Going back also needs a previous desktop that still exists, and Attn forgets the previous desktop when you switch profiles.
</details>

<details>
<summary>Where does a tile land when I move it to another desktop?</summary>

Cmd+Option+digit (Ctrl+Alt+digit on Linux), with or without Shift, puts the tile to the right of the active tile on that desktop and makes the tile active there. The shortcut creates the desktop when the digit has none. "Move to desktop…" places the tile the same way. Dropping a tile on a desktop in the sidebar puts its column at the start of that desktop's row. Dropping the tile on the "New desktop" spot that appears below your desktops while you drag makes a new desktop for the tile. In the desktop overview (Cmd+G, Ctrl+Shift+G on Linux), Shift+Enter sends the tile you came from to the desktop shown and keeps you where you are. Delegates come along only with an Option drop (Alt on Linux) or the "Move with delegates to" commands.
</details>

<details>
<summary>Which agents move when I move with delegates?</summary>

Attn moves every delegate that the agent started and that is on the agent's desktop, and the delegates those delegates started. The delegates follow the agent along that desktop's row, in the order they had. Attn leaves behind delegates on other desktops, and anything those delegates started, even if it is on this desktop. Attn also leaves behind shells you opened from the agent. The "Move with delegates to" commands appear in the command palette only when the agent you're looking at has a delegate of its own on its desktop. They leave you where you are. An Option drop (Alt on Linux) on a sidebar desktop makes the same move and takes you to that desktop.
</details>

<details>
<summary>How do I tell an agent which desktop to use?</summary>

Point the agent at a desktop by digit, by name in any case, by the label an unnamed desktop shows (such as "Desktop 12"), or by id. Send an agent to a digit with no desktop and Attn makes that desktop, whether it's a new delegate or an agent that's already running. Attn refuses a name it can't find and lists your desktops instead, and when two desktops share a name it asks for the digit or id. A new delegate opens at the end of that desktop's row, and an agent you move lands to the right of its active tile. The desktop you're on stays the same.
</details>

<details>
<summary>Why did zoom or focus turn off?</summary>

Zoom stays on for its desktop while you switch desktops, and it applies to whichever tile is active there. Focus on an agent ends when you look at another agent or leave its desktop, while focus on any other tile stays when you switch desktops. Turning zoom on turns focus off, turning focus on turns zoom off, and neither survives an app restart.
</details>

<details>
<summary>Why can't I delete a profile?</summary>

Attn deletes only an empty profile, and never your last one. Empty means the profile holds no running agents or shells, no Chief in session, no crew members other than the Chief and retired members, no automations, no other tiles, such as a browser, a markdown file, a seed, an editor or a recording, no open seeds (planted, growing or parked) and no pending delegations. [The Chief](chief.md) says how to close the Chief. When something is left, Attn refuses and counts each kind, so you can clean up or ask an agent to do it.
</details>
