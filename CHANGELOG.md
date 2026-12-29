# Changelog

All notable changes to this project are documented in this file.

Format: `[YYYY-MM-DD]` entries with categories: Added, Changed, Fixed, Removed.

---

## [2026-12-29]

### Added
- **Chat with Claude Code, Codex, agy, OpenCode and Pi (experimental).** Turn on
  Chat agents, then pick Chat in the launcher. A chat runs the agent on your
  machine and shows its work, including what its subagents and background
  commands are doing. You can switch model, effort or even agent in the middle
  of a conversation, and answer permission requests in the chat or from the
  phone, once or for good. Settings → Chat holds sign-in, downloads, the default
  for new chats and the name chats use for you.
- **Choose how much a chat may do without asking.** Every chat has a permission
  mode in its composer: Accept edits, Auto or YOLO, as far as its agent supports
  them. New chats start in YOLO. In the other modes, calls that need you wait on
  a card, and attn's own safe tools run without asking.
- **Steer a chat while it works.** Return now sends your words into the running
  turn instead of queueing them until it ends. Use ⌘Return (Ctrl+Return on
  Linux) to queue a message for afterwards.
- **Edit an earlier chat message, or go on from any point in a chat.** What you
  leave is kept as a branch, and a tree beside the chat shows them all. Before
  you send, you can have the agent summarize what it is about to forget, or put
  the files back as they were at that message. This works on the desktop and the
  phone, but not in a bot's own chat or its routines' chats.
- **Paste pictures and drop files into a chat.** A pasted picture becomes a chip
  in your text, so your words can say which picture they mean. Files dropped on
  a chat or a terminal, and pictures pasted into a terminal, reach the agent
  even when it runs on another machine.
- **See how full a chat's context is, and compact it yourself.** The chat shows a
  context meter and marks each compaction with a line. Type `/compact` or use
  the palette to compact any chat.
- **Complete skills and commands anywhere in a chat message.** The `/` list used
  to open only at the start of a draft. It now completes the word you are
  typing, wherever it stands, and shows skills and commands with their own icons
  where the agent tells them apart.
- **attnx, attn's own coding agent, in chats (experimental).** Download it from
  Settings → Chat, and attn keeps it up to date. You can connect a model
  provider from the chat's model picker, with a key or by signing in, without
  leaving your draft. The picker groups models by provider and says who pays for
  each, on each machine. OpenCode Go and OpenCode's pay-as-you-go balance are
  separate providers, and attn never moves you from the first to the second by
  itself.
- **Bots (experimental).** A bot is an assistant with one lasting chat, its own
  page for its profile and instructions, and a row in the sidebar that shows its
  last line and how many messages you have not read. Its chat shows only what
  was said, and its questions appear as cards you answer right there. Pressing a
  bot's question anywhere in attn takes you to its card. Each change to its
  instructions is shown with a Revert button.
- **See what a bot has running for you.** A line in the bot's chat follows the
  workers it started for your message, and a Workers tab in its details lists
  and searches all of them. Workers stay out of your sidebar and queue, and
  their questions go to the bot first, which answers or passes them on to you.
  Finished workers close by themselves, and a later message from the bot reopens
  them.
- **Bots can run routines on a schedule (experimental).** Create, pause, run and
  revert routines from the bot's page or by asking the bot. A routine reports
  back to the bot's chat only when it has something to say, and a run that could
  not finish says why. A run lasts until its workers are done, and the list of
  runs shows which times were skipped.
- **OpenCode runs in attn's terminals.** Pick OpenCode in the launcher, for a
  delegation, an automation or a crew member, and attn follows its turns, title
  and cost, delivers messages into the conversation, and gives it attn's tools.
  Each profile has its own private OpenCode server, so conversations stay in
  their profile and survive an attn restart. Automations on OpenCode run without
  approval prompts, but your OpenCode deny rules still hold. It is on by default;
  turn it off in Settings → Agents and models → Session defaults.
- **Choose terminal or chat for a role or crew member.** The model picker now has
  a Terminal or Chat switch for agents that run both ways.
- **Agents can publish web pages for you to try.** An ask can link an artifact:
  a self-contained page an agent made, such as a prototype. It opens beside the
  question on the Mac, in your browser on Linux, and full screen on the phone.
  Pick an element to comment on it, load a new version when the agent publishes
  one, and let the page propose an answer that you still send yourself. A link to
  an artifact in a terminal, document or seed opens in a tile beside it. On by
  default, with a switch beside Asks in Settings.
- **An ask's pictures open together in a gallery.** Press a picture to step
  through all of them, put two together on one zoom and pan, and play, pause,
  slow down or step through a GIF a frame at a time. It works on the phone too.
- **Run an ask's command from the ask.** A command block has a Run button, on the
  computer and the phone. attn runs it on the right machine, and the asking agent
  hears how it ended without you copying anything back. In a shell without
  bracketed paste, such as macOS's `/bin/bash`, a block of several lines is typed
  one command per line for you to run with Enter.
- **Links in an ask open beside the question.** Text, code, seeds, surfaces and
  module screens open as tabs in the ask's panel, so your half-written answer
  stays in view. "Move to desktop" turns any tab into a tile.
- **Asks can show a question only when it applies, and can ask for a number.**
  An agent can make a question depend on your earlier answer, and number
  questions can have a minimum, a maximum and a recommended value.
- **Dismiss a message that needs no answer.** Agents can now tell you something
  with `attn tell` instead of asking. Dismiss closes it, on the desktop, the
  phone or from the notification, without starting a turn for the agent.
- **Browser tiles have tabs.** ⌘-click or middle-click a link to open it in a new
  tab behind the page, and ⇧⌘-click to open it in your default browser. ⌘T or the
  + button opens an empty tab; elsewhere ⌘T still opens the New terminal
  launcher. ⇧⌘[ and ⇧⌘] switch tabs, and ⌘W closes the tab before the tile. Tabs
  come back after a restart and stand under their browser's row in the sidebar,
  where an arrow folds them away.
- **Pin a browser tab so nothing replaces it.** Links you click and pages agents
  open go to another tab when the shown one is pinned, and that other tab is
  reused instead of piling up. Only you can move a pinned tab. It comes first,
  stays open on ⌘W and survives a restart.
- **Star a page to keep it in a favorites bar.** The star beside the address adds
  the page to a bar under the address field, shared by every browser tile of the
  profile. ⌘-click a favorite to open it in a tab behind the current page.
- **Rename pinned browser tabs and favorites.** Right-click one and choose
  Rename, or double-click a pinned tab. The tab is only as wide as its name, so
  a single emoji makes it a small button. An empty name brings the page's title
  back.
- **The browser's address field searches and suggests.** Type something that is
  not an address and Return searches Google. On Chromium tiles, a list also
  suggests pages you visited, favorites and pinned tabs as you type. The history
  is kept per profile on this Mac, leaves out pages agents opened, and can be
  cleared in Settings. Nothing you type is sent before you press Return, and an
  address that holds a password is never searched for.
- **⌘F finds text in a browser tile's page.** Every match is marked and counted.
  Enter and ⌘G go to the next one, and Esc closes the field. A page with its own
  ⌘F, such as an online editor, keeps it. The magnifying glass in the tile's
  header opens attn's search there.
- **Back and Forward buttons in the browser tile.** They sit before the address
  and dim when there is nowhere to go. ⌘-click opens the earlier or later page
  in a new tab.
- **Open web links and pull requests in the browser tile with ⇧⌘-click.** It
  works on links in markdown tiles, seeds, notes, reviews and asks, and on pull
  requests in the title bar's card, the delegation chain card and Home. In the
  pull request card, ⇧⌘↩ does the same. A plain click works as before.
- **Browser tiles can run on Chromium (experimental).** Turn it on in Settings →
  Experimental and restart attn. Chrome DevTools open with ⌥⌘I, Chrome extensions
  can be added per profile, and an agent's clicks and typing reach pages as real
  input. Each attn profile keeps its own logins, so you sign in to sites again.
  Cookies are protected with your Mac's Keychain. If macOS asks for access,
  choose Always Allow, or browser tiles fall back to WebKit and say why. The
  engine ships inside attn.app, which makes the app and its download larger even
  while this is off.
- **Bring your Chrome logins into attn's browser.** With Chromium browser tiles
  on, Settings has an Import from Chrome button. Pick a Chrome profile and the
  sites you want, or use Select all, and attn copies their cookies into the
  current attn profile once. Known ad trackers stay out of the list until you
  ask for them. Agents can act as you on the sites you import, and some sites may
  still ask you to sign in again.
- **Downloads work in Chromium browser tiles.** A file goes to your Downloads
  folder under a free name, and a strip under the page shows progress with
  Cancel, Open and Show in Finder. attn asks before keeping a risky file type or
  a download you did not start, and blocks insecure downloads from secure pages.
- **Pages can ask for your camera and microphone in Chromium browser tiles.**
  The tile names the site and the devices and offers Allow or Block. It
  remembers the choice per site, lists the choices in Settings, and shows when a
  page is using a device.
- **See and filter your agents by role.** The sidebar's agent list now sorts
  agents into folding sections, such as Crew, Orchestrators and Builders, each
  with a count. Role icons above the waiting card narrow the card and the list to
  one or more roles. Both choices survive a restart. The phone's queue rows show
  the same role icons once attn is updated on both the computer and the phone.
- **Give each crew member an icon of its own.** Choose a built-in icon, an emoji
  or an SVG drawing in Manage crew, or use `attn crew set <member> --icon` or
  `--icon-svg`. It shows in the sidebar and on the phone. The Chief can have one
  too.
- **Seeds, agents and bots named in a text show their state.** Chats, asks,
  documents and the phone draw a small mark before each one they mention, and a
  press opens it.
- **attn can play sounds when something needs you.** Approvals, errors, asks,
  owed turns and finished delegates each have their own sound. It is off by
  default. Turn it on in Settings → Attention queue.
- **Automations can run a shell command, with no agent.** Give an automation a
  few lines of shell, such as a weekly `brew upgrade`, and attn runs them by
  hand or on a schedule without opening a session or using a model. The
  Automations drawer shows the command, who last changed it, its output while
  it runs, and a Stop button. A command has no terminal, so one that asks a
  question fails instead of hanging. It ends at its time limit, 30 minutes
  unless you set another.
- **Run an automation once at a set time, and undo changes to one.** The form has
  a new Once choice, and `attn automation revert` brings back the version before
  the latest change.
- **Choose which agents ring your phone, and reply from the notification.** Pick
  all agents, none or only some roles as each phone's default, set the bell for
  one agent, or pause a phone for a while. Asks still notify you unless you turn
  that off. You can answer simple asks, waiting agents and chats from the
  notification itself, and it goes away once dealt with elsewhere.
- **Follow and run your chats from the phone.** The phone now shows chats in
  full. You can send, steer, queue and stop, answer waiting calls, revoke
  approval rules and see pictures. Tapping an approval's notification opens the
  call it is about.
- **Open files on the phone.** Files lists what a session has shown or named, and
  you can tap a file in an ask, a chat, a seed or a terminal. View text,
  Markdown, pictures, videos and PDFs, or share them to another app. A comment
  on an agent's file goes to that agent.
- **Read and comment on your Notebook from the phone.** The new Notebook tab has
  recent notes, folders and search by name. Type at the bottom of a note to
  comment on all of it, or tap a paragraph, heading, list item or table first.
  The comment goes to your Chief.
- **Share to attn from any iPhone or iPad app.** Pick attn in the share sheet to
  send pictures, PDFs, text, links or files to an agent, with a note. It takes up
  to 20 files of 50 MB each, and says so if something was not sent.
- **The phone app is a real iPad app.** It fills the screen, turns with the iPad,
  and keeps the list at the left beside whatever you open. In a narrow window it
  works as on the phone.
- **Links and text work in a session on the phone.** Tap a link in a session's
  terminal to open it. Press and hold to select text and copy it.
- **Use surfaces and module cards on the phone (experimental).** The surfaces
  that asks and chats link, and the cards modules place in a chat, draw on the
  phone and take your input there.
- **Open code files in a terminal editor.** Turn on Settings → Files and
  locations → Run the editor in a terminal. ⌘-clicking a text file in a terminal
  then starts your editor, such as nvim, in a new terminal beside it, at the line
  the path names. Open in editor does the same for the agent's folder. Markdown
  still opens in attn. Off by default.
- **Set how wide tables, diagrams, pictures and code run in documents.** Choose
  Narrow, Medium, Wide, Full or a number of points in Settings → Appearance →
  Documents. Full stays the default, and text keeps its width.
- **Comment on diagrams.** In notes, reviews and seeds, a drawn Mermaid diagram
  takes a comment as a whole. In notes you can also open its source and comment
  on words inside it, which used to do nothing.
- **Edit seeds and notes as block documents (experimental).** With attn docs on
  (`attn_docs_enabled`), you edit a seed's plan in place, and new launcher notes
  use the same editor, with tables, columns, callouts and toggles. `.attndoc`
  files keep edits by you and your agents together block by block, and the phone
  draws these seeds natively. Converting a Markdown note, and back, stops rather
  than lose content.
- **Play recordings inside attn on the Mac (experimental).** With the video
  player on, links to MP4, MOV and M4V files play in attn, also from another
  machine and from the second the link names.
- **See when a pull request is in the merge queue.** Pull requests on Home show
  their place in the repository's merge queue beside the CI mark.
- **Preview, restore and discard worktrees.** The Worktrees list shows the
  worktrees attn saved, with Restore and Discard. A cleanup preview says which
  worktrees would go and why the others stay. `attn worktree preview`, `restore`
  and `discard` do the same from a terminal.
- **Clean up idle worktrees automatically (experimental).** With Idle worktree
  cleanup on, attn saves and removes worktrees nobody has used for 14 days,
  whether or not their branch is merged. Other machines are covered too: each one
  first tells you and waits three days. You can change the number of days, and
  low disk space makes it act sooner. Reopening a worktree's session or seed
  brings it back.
- **Update Codex on any of your machines.** You can check, update or restart
  shared Codex on a chosen machine, or on your home and all outposts. Each
  machine waits until its Codex agents are idle.
- **Surfaces: agents can put a small interface in front of you (experimental).**
  With `attn surface open`, an agent can show a form, a choice, steps, a table
  or pictures beside its session or beside a question, and gets your answers
  back. When an agent submits a form, it is named as the sender instead of you.
- **Extend attn with modules (experimental).** A module is a folder in your
  profile that adds screens, data, commands and programs to attn. Its screens can
  stand in a tile, the sidebar, the title bar or a chat, or fill the window. It
  can add palette commands with their own shortcuts, open chosen file types, also
  on another machine, and accept and give files by dragging. The built-in
  Sessions module is the first.
- **Agents can build and change modules (experimental).** They use `attn module`,
  and `attn module pull` and `push` work from any machine. Saving a file is enough
  to run the new version. A module with a broken command is refused while the
  version before keeps running, problems show above the screen with a button to
  the line, and `attn module undo` goes back.
- **Agents can work with any tile (experimental).** `attn tile` lets an agent
  list tiles, picture them, use them and wait for what they report, without
  moving your view or taking the keyboard.
- **Let other programs on your computer use attn (experimental).** An MCP client
  can pair with one profile and work with its sessions and garden over a local
  endpoint. Access is off by default and can be revoked. An ask that such a
  program answers names the program.
- **Two catch-up skills join the Attn Stack.** `a-catchup` gathers what changed
  since your last message into one ask, and `a-catchup-video` tells it as a
  short subtitled video.
- **attn keeps the error when it crashes.** The app writes a small private file
  beside its other logs, and `attn debug ls` lists it. Nothing is sent anywhere.

### Changed
- **The attention supervisor is on for everyone.** attn watches agents that stop
  quietly, puts them in your queue when you are needed, nudges them when they can
  go on alone, and closes delegates whose work is done. It now understands
  automations that have another run due, and leaves crew members alone. When its
  rules cannot decide, it asks a model on your account, and Settings → Costs
  tracks that. Every home starts with it on after this update, even if you had it
  off. Turn it off in Settings → Decision.
- **Every home shows machine health, now with the last hour of load.** The
  Machines button in the title bar, the Machines tile, Settings → Machines and
  `attn machine ls` no longer need an experimental setting. The tile draws what
  each agent's work used over time, for CPU and memory. You can step back to a
  moment, pick an agent and find a process by name.
- **Beds, lenses and pulses are part of every Garden.** The Garden opens on Now,
  with Triage and All beside it, and seeds carry one-line pulses about their
  progress. An agent can no longer close itself over a seed it is still growing.
- **The launcher lists each repository once, wherever its clones are.** Enter
  starts it on the least busy machine, or the one you pinned, and clones it there
  if needed. Harnesses now stand beside the project list with a switch between
  CLI and chat, and Terminal and Note are choices there too. Every choice carries
  its logo.
- **Model pickers show what will actually run.** The vague "Default" row is gone.
  The model and effort in use are selected and named, and pickers refresh when
  they open. Claude choices such as "opus" could change version with a release,
  so attn now saves the exact version and converts the choices you already made.
  Codex's standard model is now gpt-6.1-terra.
- **Your words reach a busy agent sooner.** Annotations, Quick Captures and
  answers you send to Claude now reach it once its turn has run 5 minutes,
  instead of waiting for the turn to end. After 20 minutes, mail from other
  agents also arrives at the agent's next step, where its harness allows it.
- **Messages sent with `attn agent msg --as-user` count as your own words.** They
  reach a working agent the way a Quick Capture does, instead of waiting like
  mail from another agent.
- **Messages between agents always say who wrote them.** Agents can tell a
  colleague's message from yours.
- **attn no longer types into Claude while Claude is starting.** Messages wait
  until Claude Code's attn mod is connected, so they can't mix with what you type
  or answer a question on screen.
- **Agents know attn's commands from the start.** Claude Code and its subagents,
  Codex, agy and Pi now get the whole list of what attn can do when they launch.
  Several used to see only part of it, or nothing. Pi chats can now use attn's
  tools directly.
- **Agents start without a folder-trust question where you already work.** Claude
  Code and Codex no longer stop to ask in your projects folder, your Notebook, or
  a repository that an agent of the profile has worked in.
- **Every Codex session runs on shared Codex.** A Codex session that an older attn
  started in its own terminal moves over, with its conversation, the next time
  you reload it. Reload it before closing it with `--compact`.
- **An outdated Claude Code is named as the problem.** When your Claude Code is
  too old for attn's model list and chats, attn tells you to run `claude update`,
  and reads the new version without a restart.
- **Chats have a new look and stay easier to follow.** While an agent works, its
  tool calls fold into one live line above the composer, with the current call
  and how many ran or failed. Commands show what the agent says they do, and
  opening one shows it in full.
- **Long chats compact before they make you wait.** Codex chats compact in the
  background at 85% of the model's window. Large idle Claude chats compact just
  before their prompt cache expires, which you can turn off in Settings → Chat.
- **Markdown files open in one editor.** There is no separate reading view: you
  read and type in the same place, also for files on other machines. Tables edit
  in place, Mermaid blocks draw as diagrams until you open them, and pictures,
  callouts and code look the same while you edit.
- **Text is easier to read.** Prose has shorter lines, lists use the same size as
  the text around them, and inline code no longer sits in boxes. This covers
  chats, documents, reviews, seeds, asks and the phone.
- **The block editor's menus float instead of pushing the text down.** Block
  handles appear only under the pointer, a new add button puts a block below,
  and the insert menu shows each block's Markdown shorthand.
- **Every file link opens the same way.** Links in chats, asks, documents, seeds,
  notes and terminals now show the file in attn when it can, fetch it from
  another machine when needed, and say why when they cannot. A seed's Markdown
  files and pictures open in attn instead of Xcode or Preview.
- **Edit files on another machine in place.** A text or code file on an outpost
  used to open as a copy you could not save. The editor tile now reads and saves
  it where it lives, and links open at the line they name.
- **Files linked in asks and chats are kept.** If the file is later gone or its
  machine is away, the link opens a read-only copy and says when it was made.
- **Unsent text survives closing the app.** Chat messages with their pictures,
  ask answers, terminal annotations and Quick Capture drafts are saved as you
  type, also without a connection. A chat's unsent message is shared between the
  desktop and the phone.
- **Browser pages agents use stay loaded.** An agent can go on working in its page
  while you visit other desktops, switch profile or hide attn, and the page is
  as you left it when you return. attn keeps up to 8 such pages beyond the ones
  you have open, for up to 8 hours without use.
- **Deleting a worktree saves it first.** attn keeps the worktree's work in local
  Git and leaves the branch alone. Unfinished changes are saved only after you
  see what they are, and open sessions close only if you ask. Force delete is
  gone.
- **A missing worktree comes back when you return to its work.** Reopening a
  session, resuming a seed, or mail that wakes a waiting agent puts the worktree
  back in its place first. If attn can't, it says why.
- **Find an agent by its seed.** The sidebar's agent filter also matches the id
  or slug of the seed an agent tends.
- **Press the ask mark on an agent's row to open its question.** The mark and the
  row's age stay in place while the pointer is on the row.
- **An ask's opening heading is its title.** Asks no longer show the subject and
  a second heading above the text, and Copy ask follows the same rule.
- **An agent tile's title uses the room that is free.** Long seed titles were cut
  short even in a wide tile. Other details in the header now give way only when
  the title would get too small.
- **A tile dims when its machine is away.** Its strip fills with the warning
  color, so it no longer looks as if it still takes your typing.
- **Vim keys move through lists too.** With vim keys on, h, j, k and l work as
  arrows in the delegation chain, the pull requests and seeds cards, the
  overview, Arrange mode and the profile switcher.
- **Terminals pass sideways swipes to programs that use the mouse.** You can now
  move a wide table in Claude Code with the trackpad. Shells still ignore a
  sideways swipe.
- **Decision and Background agents settings are easier to scan.** Related
  settings stand together in groups, and long explanations moved to the guide.
- **Harness settings now name the kind of session they set.** For example,
  `default_model_<harness>` is now `default_terminal_model_<harness>`, and
  `<harness>_executable` is now `<harness>_terminal_executable`. attn moves your
  stored values, but scripts must use the new names.
- **Reading a transcript starts with the newest part.** `attn session transcript`
  now returns the latest messages first, pages back from there, and can search.
- **`attn instance stop-app` refuses to quit your main app without `--force`.** A
  script that forgot to name an instance used to close it.
- **Older phone apps must be updated to connect.** Settings → Phones marks a phone
  whose app is too old. After the update its pairing works again, with no new
  code to scan.
- **The app starts faster and uses less memory at rest.** It now launches in
  little more than half the time.
- **Updating a source install is much faster after small changes.** Only what
  changed is compiled again, and a slow Mac now has three hours for a first
  build instead of one.
- **Dates put the month first.** Routines, automations, crew letters, bots and
  the phone app now write dates like "Sat, Dec 19".

### Fixed
- **Agents that wait for you show it reliably.** A session could settle as idle
  although its agent had asked something, after a quick second turn, a restart
  or a late check, and an agent that had just begun to wait could be missing from
  the queue. An agent with several open asks also stays in your list until you
  have answered them all.
- **Claude stays "working" while a goal keeps it going.** A `/goal` or a Stop hook
  that refused to let Claude finish made attn settle the session, or call you,
  while Claude was still at work.
- **Agents that wait on background work get your attention when they should.** The
  attention supervisor could skip its 20-minute check, or open a turn for you
  that closed again before you saw it.
- **Agents waiting on their own background command take messages.** Claude Code
  agents with a build or test still running showed as busy, so your messages
  waited. They now get them at once, and attn judges better whether such an
  agent is done, waiting or asking you something.
- **A closed session no longer comes back owing you a turn.** Closing a session
  now settles its turn, so resuming it starts clean.
- **Sessions come through restarts better.** An agent that was starting when attn
  stopped no longer fails with "already exists", and one that had not begun, or
  whose terminal died early, gets its opening prompt again. Reloading no longer
  closes the fresh agent or shows a reloaded shell as exited. Hidden Codex and
  OpenCode sessions can be reopened.
- **Work cut off by a quit or crash is finished at the next start.** This covers
  closing sessions, removing worktrees, retiring crew members and converting
  documents, which could be left half done.
- **`/clear` no longer gets stuck.** Using it while a session was still starting
  could leave it unanswered. A conversation change also no longer holds up
  updates to every window.
- **A refused reopen leaves the session as it was.** It used to lose when and why
  it was closed, or could end up sharing a conversation with another session.
- **Sessions started from a repository get a title.** They kept the repository's
  name instead of being named after your first prompt. While they start, they
  show the repository's name, not a long id.
- **Retrying a failed launch keeps you on its tile.** In queue flow, attn took the
  retry as you being done and moved on.
- **Clicking a session gives it the keyboard again.** With a document open beside
  it, typing could keep going into the document even after a click in the
  session. The keys that move between tiles now work there too.
- **Selecting a chat lets you type right away.** The message field often lacked
  the keyboard, and with vim keys on, your letters moved the page instead.
- **Chats say why a run failed, and don't get stuck.** The reason and next steps
  show in the chat, with a Retry button when the agent dies while starting, and
  your message comes back. A chat that kept failing could look busy forever, or
  stop taking messages after an MCP server problem. Reload now works while the
  agent is busy.
- **"Always" no longer allows any code.** Approving a command such as
  `python3.12 -c` or `deno eval` could offer a rule that let the agent run
  anything with that program. It now covers only that exact command.
- **Tall approval cards must be read before a key approves them.** Return used to
  work while the command and buttons were still off screen.
- **Chat costs are right for long Codex runs.** Many small calls were priced as
  one huge request, up to twice the real cost. GPT-6.2 Sol, GPT-6.3 Astra, Claude
  Opus 5.6 and Claude Sonnet 5.6 now show a cost too.
- **Claude shows as signed in when you use claude.ai.** Settings treated every
  claude.ai sign-in as signed out.
- **Phone notifications stay while an agent still needs you.** Opening the phone
  app, or attn waking the agent, no longer clears them. If an agent changes an
  ask after its notification offered quick answers, that notification goes away,
  so you can't answer a question you haven't seen.
- **Android asks you to unlock before answering from a notification.** Quick
  answer buttons used to work on a locked phone.
- **You can type decimals when answering an ask on the phone.** In regions that
  write decimals with a comma, the keyboard offered no point, so Send stayed off.
- **Picking an answer in an ask no longer scrolls you away.** attn jumped to the
  next question's choices and could skip past its text. Now it stays put, and Tab
  moves on.
- **Documents stay where you left them.** Changing desktop or profile, going Home
  or restarting attn used to send a document back to the top. It now returns to
  the same paragraph, even if someone edited the text above it, and half-written
  comments survive the trip.
- **Commenting no longer scrolls the document away.** Opening a comment far down
  a document jumped to the top and hid the comment box. The document now stays
  put, and the whole box stays in view as you type.
- **A comment you drop from a note stays dropped.** It could still go out with
  your next comment.
- **Your typing is safe when you switch away or an agent edits the same text.**
  Edits to notes and block documents could be lost when you switched profile or
  left right after typing, while the document was still opening, or when an agent
  replaced, moved or deleted the block you were in. An outside change could also
  be added twice, and list items an agent added could be dropped or folded into
  the item above.
- **What you do right before closing the app or phone counts.** An answer or
  edit sent just before the connection ended could be dropped.
- **Markdown in Edit mode follows the file on disk.** When an agent rewrote a file
  outside the Notebook, the editor kept the old text and your next save hit a
  conflict.
- **Notes on Linux stay current after many files change at once.** attn missed
  changes that the system dropped, so an open note could stay old.
- **Editing a table keeps its left-aligned columns.** Changing one cell removed
  the explicit alignment from columns you never touched.
- **Long lines in code and Mermaid blocks stay in their box while you edit.** They
  ran out over the page. The box now scrolls sideways and follows the caret.
- **Mermaid diagrams are readable in dark mode.** Nodes with their own colors lost
  their fill and showed dark text on a dark background.
- **Converting a file keeps its tile.** The tile used to stay on the old path and
  say "file not found". Documents are now titled by their first heading.
- **Pasted text can no longer run commands by itself.** Hidden control characters
  in text copied from a web page could end the paste early, so a line break sent
  it. attn now removes them, also from messages it types to agents.
- **Terminals no longer freeze after a full-window view closes.** Opening and
  closing Asks or the Notebook twice over a terminal could leave it showing an
  old picture and ignoring keys.
- **Terminals redraw correctly when you come back to them.** Screens with long
  wrapped lines could lose a row or draw later output in the wrong place.
- **Terminal programs get one answer to each question they ask.** Some asked about
  the terminal and heard nothing while it was hidden, or got answers twice that
  looked like typing.
- **Accented letters show correctly in fish and bash terminals on a Mac.** attn
  sets a UTF-8 language when your shell sets none.
- **Relative file links in a terminal open.** ⌘-click on a link to a file such as
  `areas/x.md` used to do nothing. It now opens the file from the session's
  folder.
- **Embedded frames no longer take over the browser tile.** Opening Gmail could
  end on a blank page with an odd address. Frames now load inside their page, and
  the tile identifies as Safari, so Slack no longer asks you to change browsers.
- **No white flash while a browser page loads.** The tile keeps attn's background
  until the page paints.
- **Screenshots of a hidden browser page are current.** An agent's screenshot or
  PDF could miss what had appeared since the page left the screen.
- **Tiles with the Islands look can be dragged again.** Dragging one by its header
  did nothing, which also affected Home.
- **A closed agent's tile no longer stays frozen over Home.** This could happen
  when two turns closed shortly after each other.
- **Emoji from the macOS picker reach attn's text fields.** Picking one with
  ⌃⌘Space or fn+E inserted nothing.
- **Quick Capture gives the keyboard back more reliably.** After you switched to
  attn with the panel open, closing it could leave attn in front instead of the
  app you came from.
- **Enter works in the model picker when the list arrives late.** The first match
  is now marked as soon as there is one.
- **Shortcuts wait while a pairing or merge needs your answer.** Opening the
  palette behind the dialog left the keyboard on its buttons, so a typed space
  could deny a pairing.
- **Opening a numbered desktop works after Sort desktops.** With Home hidden, it
  could fail with an error.
- **What's new stays closed.** It could cover the app again at launch after you
  had closed it.
- **attn no longer quits when a covered window loses focus.** That could happen if
  an agent closed while you were renaming it.
- **An odd edit or picture no longer brings everything down.** An agent's edit
  that took in a blank line could stop attn, and a damaged picture printed in one
  terminal could end all of them.
- **One profile's Notebook stays out of another's.** Naming its path could open,
  list or change files that belong to a different profile. attn's own data folder
  is protected the same way.
- **A stashed chat draft stays in its profile.** It could show up in, and be sent
  from, another profile. Many smaller leaks between profiles are closed too.
- **Automations keep to their schedule.** One saved seconds before its time could
  skip that run, and one switched back on could run at once for a time it had
  missed.
- **Automations run again after a change to them was cut off.** Later runs could
  be refused until you edited the automation. attn now starts a fresh agent on
  the same seed.
- **Waiting agents hear about finished seeds.** An agent could sleep until its
  deadline, and a plot's tender could miss a harvest, when attn restarted or the
  seed closed at the wrong moment.
- **Delegations route and recover correctly.** Automatic routing now works for
  agents that only run in chats. A delegation at an existing seed goes on after a
  restart, and a failed one gives the seed its earlier authorization back.
- **Replies about a closed seed reach the agent.** Your reply to a message whose
  seed was already harvested now goes to the session that wrote it.
- **Landed worktrees are cleaned up.** The hourly sweep kept finished worktrees
  because of leftover build files, or because work had landed by rebase or
  squash. A repository can now list what its build makes again in
  `.attn/rebuildable`. Worktrees that used Git's rerere can be deleted too.
- **A failed launch no longer deletes your own branch.** One Git error at the
  wrong moment made attn take the branch for its own.
- **Outposts recover more cleanly.** Removing an outpost works when its connection
  drops midway, a rebuilt one keeps its sessions, and an update no longer leaves
  its chats stuck at "launching". The last output of a terminal there now arrives
  in full.
- **The first Notebook sync to another machine no longer stalls.** It could take
  minutes while nothing was being sent.
- **Plugins get more time to start and stop completely.** Updating a plugin on a
  busy machine no longer fails after 15 seconds, and a removed plugin no longer
  leaves its helper programs running.
- **Backups always include your chats.** After a restart, backups could hold no
  chats until one was opened.
- **`attn doc delete … --help` prints help instead of deleting.** The same goes
  for `undefine`, and `undefine`, `put` and `delete` now refuse arguments they do
  not know.
- **Forget this install works with a damaged token file.** The analytics setting
  failed with the same error it told you to fix. It now starts a new install and
  says that the server's copy stays.

### Removed
- **Sigma is gone.** The experimental harness and its setting have been removed,
  along with plugins that run agents through a shared server. Chat agents take
  its place.
- **Views are gone.** Module screens and surfaces now draw everything that
  agent-written views did. View tiles leave your desktops, and stored views are
  deleted. Home now shows only while both surfaces and modules are on.

<!-- changelog-commits: 39a615f79275a8d724ab6ec5a57e99ae3a470f5e..e8f62994b98fcc176199f799fc6dc105e1167d64 -->

---

## [2026-12-28]

### Added
- **Open a session's files on the phone.** **Files** on an agent's screen lists
  what the agent edited, opened, sent or named. Tap one to read it, or tap its
  path in the terminal or the chat. A comment on the file goes to that agent.
  Update attn on the computer too. See
  [The phone app](docs/guide/reference/phone-app.md#open-a-sessions-files).
- **Comment on a note from the phone.** Tap a paragraph, a heading, a list item
  or a table, or nothing for the whole note, and send. The profile's Chief gets
  the comment, it stands on the note on your computer too, and the replies show
  on the phone. A comment written while the computer is away is sent when it is
  back. Update attn on the computer too. See
  [The phone app](docs/guide/reference/phone-app.md#comment-on-a-note).
- **Read your Notebook on the phone.** The phone app has a **Notebook** tab with
  your latest notes, your folders and a search by name. Links between notes open
  on the phone. Update attn on the computer too. See
  [The phone app](docs/guide/reference/phone-app.md#read-the-notebook).
- **Go on from any message of a chat.** Edit a message you sent, or pick an
  earlier one in the chat's tree, and send. The turns you leave stay as a branch
  that you can read and, with most agents, go on in. You can give the agent a
  summary of them and take your files back to that point. See
  [Branches](docs/guide/reference/sessions.md#branches).
- **Automations that run a shell command.** An automation can run shell lines on
  a schedule or by hand, with no agent, such as a weekly `brew upgrade`. Choose
  **Shell command** under **Runs** in the form, or write `command` in the YAML.
  The drawer shows the command, what it printed and how it ended, and has
  **Stop** while it runs. A failure shows as **Failed**, with the last lines and
  **Run again**. `attn automation output` and `attn automation stop` do the same
  from a terminal.
- **Name your pinned browser tabs and favorites.** Right-click one and choose
  **Rename**, or double-click a pinned tab, and type any name. A single emoji
  makes it as small as a button. Rest the pointer on it to read the page's title
  and address. An empty name brings the page's title back.
- **Fold a browser's tabs in the sidebar.** The arrow at the start of a browser's
  row hides its tabs and brings them back. While they are hidden, the row shows
  how many there are, and a dot when a page's title starts with a count, such as
  `(3) Inbox`. Attn remembers it for each browser tile.
- **Choose how wide tables, diagrams, pictures and code run.** On a wide tile
  they took all of it. In Settings → Appearance, pick **Table, diagram, picture
  and code width**: Narrow, Medium, Wide, Full or a number of points. It applies
  to markdown files, notes, seeds, asks and reviews. Full, as before, is the
  default.

### Changed
- **The attention supervisor is on by default.** Every home starts with it on,
  even if you had it off while it was experimental, and you can turn it off in
  Settings → Decision. Attn watches agents that stop quietly, puts them in your
  queue when you are needed, messages them or their dispatcher first when they
  can still act, and closes delegates whose seed is harvested or withered. When
  rules cannot decide, it sends what Attn knows of an agent and the end of its
  last message to a model on your account.
- **Terminal and Note are choices in the launcher.** Both stand under the
  harnesses in the left pane, with their keys, and the one you pick is marked.
  The footer no longer lists Note.
- **Browser tabs stand inside their browser in the sidebar.** They are smaller,
  set in under the browser's row and joined to it by a line, and the tab you see
  is marked.
- **Long Claude and Codex chats compact on their own.** While a long Claude chat
  sits idle, Attn has Claude summarize it so your next message costs less.
  Earlier messages stay visible, and you can turn off **Autocompact idle Claude
  chats** in Settings → Chat. Every Codex chat now compacts in the background at
  85% of its context window.
- **Every launcher lists each repository once.** The experimental **Repositories
  on every machine** setting is gone, so every home now gets this launcher,
  `attn delegate --repo`, and each machine's projects folder in **Settings →
  Machines → Details** (including homes that had turned the setting off). With
  an outpost added, **Enter** on a repository starts on its pinned machine, or
  else on the least busy reachable machine that offers the harness. If that
  machine has no clone, Attn clones the repository there first, so **Enter** can
  start in a fresh clone without unpushed work from elsewhere. Press **→** or
  **Tab** on a repository to pick a machine, clone, or worktree. In that list,
  **Cmd+P** (**Ctrl+Shift+P** on Linux) pins a machine and **Cmd+D**
  (**Ctrl+Shift+D** on Linux) sets a machine's default clone. Type `owner/name`
  to clone a repository no machine has, or `<machine>:<name>` to start on a
  specific machine. A home with one machine always starts there.
- **Opening a pull request from Home finds the clone by its remotes.** Attn no
  longer guesses a folder by name or requires a Projects folder to be set. It
  finds any clone whose remote matches the pull request's repository, leaves
  other repositories with the same folder name alone, and follows the launcher's
  routing and cloning rules. With an outpost added, it can therefore start on
  another machine.
- **Non-repository paths fail directly.** Passing a folder that is not a Git
  repository now returns `repo path not found` instead of searching neighboring
  folders for a repository of the same name.

### Fixed
- **A note's title no longer disappears.** When you switched the launcher to Note
  while choosing a clone or a worktree, the title you typed did not show.
- **Launcher places and named-machine search.** On a home with one machine, a
  repository's places footer no longer shows **pin machine**. Searching with
  `<machine>:<name>` no longer probes folders on that machine. Repository folders
  now show the same icon in every launcher list.

### Fixed
- **A document stays where you left it.** Notes, plans, seeds and asks open
  again at the paragraph you were reading after you change desktops or profiles,
  go Home, show another tile alone, pop a tile out, or restart attn. When
  somebody edited the text meanwhile, attn finds the paragraph again, or the
  nearest one that is left. A half-written comment and an open find field also
  wait for you when you change profiles.

## [2026-12-27]

### Added
- **Open outpost files in a module.** A link or `attn open` on an outpost now
  opens a file in the module you chose for its type, as at home. Nothing is
  copied: the module's program runs on the outpost, next to the file. Needs
  **Modules** and **Tile calls and file openers** in Settings → Experimental.

### Changed
- **An ask stays where you are when you pick an answer.** Picking a choice no
  longer scrolls to the next question's choices, past its text and pictures.
  Tab still moves on to the next question.

### Fixed
- **Letters such as å show right on a Mac with fish or bash.** Attn's terminals
  and agents had no `LANG` there, so `ls` showed `??` and `less` showed codes
  in their place. On macOS 15.4 and later they now get `C.UTF-8`, as zsh does
  since macOS 26. A `LANG` that your shell's own files set still wins, and dates
  and sorting stay as they were.

## [2026-12-26]

### Fixed
- **A plugin command is done when its sessions take input again.** Updating,
  replacing, linking or reloading a harness plugin answered a moment too early,
  so a prompt sent right after it to a running session could be refused. The
  command now waits for those sessions. When an update or a replacement does not
  bring them back within a minute, it fails and Attn restores the previous copy.

## [2026-12-25]

### Changed
- **A link in an ask stays in the ask.** Text and code now open beside the
  question instead of closing Asks.

## [2026-12-24]

### Added
- **Watch a recording in Attn, on the Mac.** Turn on **Video player** in
  Settings → Experimental, and a link to an MP4, MOV or M4V plays beside the ask
  that names it, or in a tile when the link is anywhere else. It starts before
  the whole file has arrived, also from another machine. A link that ends in
  `#t=450` starts at 7:30. Space plays and pauses, the arrow keys move 5 seconds,
  `,` and `.` move one frame, `[` and `]` change the speed, and `f` fills the
  window. A WebM file, and every video on Linux, still opens in its app.

### Fixed
- **A profile's Notebook stays in its profile.** An editor tile, the files pane,
  the note finder, the file opener and the New Agent folder picker could reach
  files in another profile's Notebook when they were pointed at its folder or at
  a folder around it. They now refuse and say why, and a folder around it no
  longer shows it. On a Mac, typing the folder's name in another letter case does
  not get past this either.
- **Attn's own data folder stays closed.** On a Mac, typing the folder's name in
  another letter case could open it in an editor tile, save into it, or make it a
  Notebook folder. It is now refused in any letter case. Searching for a file in
  a folder around it, such as your home folder, no longer lists what is inside.
- **An edit made just before a profile switch is saved.** Text typed in a note, a
  document or a file less than a second before switching profile, or while an
  earlier save was still under way, was refused after the switch and lost. It is
  now written to its own file. Typing in a Collab document, a block document or a
  seed's plan and undoing an edit in a review survive a switch the same way.
- **Typing in a block document that is still opening is kept.** Text typed in the
  moment before the document finished opening, such as right after switching back
  to its profile, disappeared. So did text whose save had failed or met a changed
  file, when its tile was shown again.
- **A chat in its own window hears every answer.** An answer that came back at
  once could go to the main window instead, so what the chat's window had asked
  for, such as saving an unsent prompt, never finished there.
- **A chat opens at once in a window used again.** After a switch to another
  profile, a chat in its own window could stay at "Opening the chat…" until
  something else in Attn changed.

## [2026-12-23]

### Added
- **Back and Forward in the browser tile.** Two buttons before the address take
  the tab back and forward, and are dimmed when there is nowhere to go.
  Cmd+click (Ctrl+click on Linux) opens that page in a new tab behind the one you
  are on.
- **Swipe sideways in a terminal.** A sideways trackpad swipe now reaches
  programs that track the mouse, so a table wider than the screen in Claude Code
  moves with your fingers. A swipe goes one way: scrolling up or down never
  moves the table sideways. In a shell, a sideways swipe still does nothing.
- **Drop a file on an agent.** Drop any file on a chat or a terminal, or paste a
  copied one, and the agent can read it, also when the agent runs on another
  machine: Attn copies the file there first, up to 2 GiB, and shows how far it
  is. A chat message names the file where you put it, and a terminal gets the
  file's path typed, for you to send. A picture pasted into a terminal on another
  machine arrives the same way.
- **Files an ask or a chat links still open after they are gone.** Attn keeps a
  copy of each file that an ask or an agent's chat message links. When the
  file's machine is off or the file was deleted, the link opens the copy and
  Attn says when the copy was made.
- **A crash leaves its error message behind.** When the app crashes, it writes
  what went wrong and where in the code to a `crash-` file, in the folder that
  `attn debug ls` names. The last 10 crashes stay on your computer, readable only
  by you, and Attn sends them nowhere. The message can quote a bit of the text
  Attn was handling, so read a file before you share it.

### Changed
- **A calmer top row in the browser tile.** The star now stands before the
  address, and the new-tab button is inside the address field, at its right end.
  A tile too narrow for all the buttons hides DevTools, the pin or the star, so
  the address keeps its room.

### Fixed
- **Switching profiles from a module tile no longer quits Attn.** With the
  keyboard in a module's tile, Cmd+Shift+U could close Attn when the pointer
  rested low in the window and the other profile had more in it. And if Attn does
  crash while Chromium runs its browser tiles, it now ends at once, so opening it
  starts it again. Before, a dead Attn with no window stayed behind.

## [2026-12-22]

### Added
- **Pin a browser tab.** Press the pin in the browser tile, or Option+Shift+Cmd+P
  (Ctrl+Alt+Shift+P on Linux), to keep a page such as your mail. A link from a
  session, a document or an agent then opens in another tab, and the next one
  reuses that tab. Only you change a pinned tab's address, Cmd+W leaves it open,
  and it is back after a restart.
- **Browser favorites.** Press the star in the browser tile to add its page to a
  bar under the address, the same in every browser tile of the profile. Click a
  favorite to open it, or Cmd+click (Ctrl+click on Linux) for a new tab behind
  the page.
- **Dismiss an ask that asks you nothing.** An ask with no questions now shows
  Dismiss in place of Send, on the computer and the phone. Press it, or
  Cmd+Enter (Ctrl+Enter on Linux), to close the ask without writing anything:
  the agent gets no message and does no work. Write a note and the button sends
  it instead. A phone notification that shows the whole text has Dismiss too.
- **`attn tell`.** Agents tell you what needs no answer with `attn tell`, and
  `attn ask` now needs at least one question. An agent can finish its seed while
  something it told you is still open.

### Fixed
- **Commenting far down a document.** Opening a comment on selected text no
  longer jumps the document to the top and hides the comment box. The document
  stays where you were reading while you write, save or cancel.
- **Typing in a session beside an open document.** Click the session, or press
  Cmd+Option+Left or Right (Ctrl+Shift+Left or Right on Linux), and your typing
  goes to it, also after you edited a paragraph or a table cell, wrote in a
  comment box or used find in the document. What you wrote there stays, and a
  table cell or block is highlighted only while you type in it. In a review
  document, close its search, comment or edit box first. On Linux,
  Ctrl+Shift+Left or Right still selects words in a markdown file's text, so
  click the session there.

## [2026-12-18]

### Added
- **`a-catchup` and `a-catchup-video` in the Attn Stack.** Type `/a-catchup` in
  Claude Code (`$a-catchup` in Codex) to catch up on what changed since your
  last message, check whether the branch or pull request is stale, and put every
  waiting decision in an ask with its visuals. Type `/a-catchup-video` (or
  `$a-catchup-video`) for a short subtitled slide video delivered through an
  artifact beside the ask.

## [2026-12-16]

### Fixed
- **Links and text in a session on the phone.** Tap a link in a session's
  terminal to open it in your browser. Press and hold to select text there and
  copy it. The terminal stays still while you have text selected.

## [2026-12-14]

### Added
- **Open code files in a terminal editor.** Turn on Settings → Files and
  locations → Run the editor in a terminal. ⌘-click on a text file in a
  terminal then starts your editor, such as nvim, in a new terminal beside it,
  at the line the path names, and Open in editor does the same for the agent's
  folder. Markdown still opens in attn. Off by default.

### Changed
- **A harness's settings say which kind of session they set.** The program
  setting `<harness>_executable` is now `<harness>_terminal_executable`, and
  `default_model_<harness>`, `default_effort_<harness>` and
  `default_context_window_cap_<harness>` are now
  `default_terminal_model_<harness>`, `default_terminal_effort_<harness>` and
  `default_terminal_context_window_cap_<harness>`. attn moves your stored
  values to the new names when it upgrades, on every machine. Scripts that set
  the old names must use the new ones; the old names are refused. A chat's
  program is `<harness>_chat_executable`, and a chat no longer starts on a
  terminal's default model.

## [2026-12-07]

### Changed
- **Every Codex session runs on shared Codex.** A Codex session that an older
  attn started in a terminal of its own moves onto its profile's app-server,
  with its conversation, the next time you reload it or it starts again. Until
  then, closing it with `--compact` is refused with a message that says to
  reload it first.

### Fixed
- Plugin MCP servers reach Codex only through its conversation's config. A
  plugin's header and environment values no longer land in a Codex terminal's
  environment, and a plugin server named like one in your Codex config no
  longer stops Codex.

## [2026-12-06]

### Added
- **Start a note in one step and write it with an agent.** Press ⌘⌥W anywhere,
  ⌥N in the launcher or ⌘N inside the Notebook, or choose New note in the
  palette. Type a title and press Enter. attn creates
  `writing-inbox/<title>.md` and opens it in the live editor beside the session
  you were in. If a note with that name already exists, attn opens it, and Tab
  picks another folder. Each note's status line names its agent (`→ name`), and
  ⌘⌥T picks another. Select text, press ⌘⌥/ or click Comment, and Enter sends
  your comment to that agent. `attn open` on a Notebook note opens the live
  editor beside the agent that ran it. Agents know to draft posts, plans and
  letters with you this way.
- **See and review what agents changed in your notes.** Text that another
  writer added to a live note gets a dashed underline in its author's colour.
  Removed text leaves a "removed N words" pill. The status line counts the
  edits waiting for review. ⌥N jumps to the next edit and opens its card. In
  the card, R marks the edit reviewed, Revert takes it back and Open session
  shows the agent. Esc closes the card, and the next ⌥N moves on. Typing inside
  an edit reviews it. Holding Alt tints every author's text. "On this page" puts
  a dot beside each heading whose section has an edit waiting.
- **You decide how much agents may change in your notes.** Agents edit a note
  one passage at a time through attn. A new setting, "Agent edits to your
  notes" in Settings → Files and locations, controls what happens next. By
  default, an edit that touches your own text waits as a suggestion card, and
  an edit to the agent's own text applies. You can also have every edit wait,
  or every edit apply.
- **Refine a Notebook passage from a card in the margin.** Select text and press
  ⌘K to Tighten, Clarify, Make a list, Diagram or type your own ask. Each
  suggestion appears as a card beside its passage, with its word changes shown
  in the text. Tab accepts and Esc drops the focused card. Next-review steps
  through every card.
- **Automation runs can stay out of your queue.** Each automation has a "Runs
  join the queue" switch (`join_queue` in YAML). Runs with it off, and anything
  they delegate, wait in a separate automations queue listed in the sidebar's
  Automations section. ⌘⇧J opens that queue's oldest owed turn. In queue flow,
  settling or closing one of its agents walks the rest of that queue before you
  go back to the main queue. The rail marks each waiting agent wherever it
  sits. A run in this queue that stops on its own doesn't buzz your phone.
  Approvals, failures, asks, turns an agent opens and runs you prompted still
  notify you.
- **Automation runs that have nothing for you close themselves.** A run in the
  automations queue closes when its result needs nothing from you. Otherwise it
  opens its turn for you. Clicking a closed run in the drawer's run history
  reopens it on its conversation.
- **Set up a chat's provider without leaving the chat.** When a Sigma chat's
  provider isn't signed in or installed, the model picker opens on its setup.
  From there you can sign in, paste a code from a browser page, use a terminal
  or download the provider. Setup ends on the provider's models. Pressing Send
  after a sign-out opens it too and keeps your words. Closing the picker leaves
  setup running, and ← or Cancel stops it. Settings → Agents lists each
  machine's chat accounts with the same setup and a Sign out button. If a
  sign-out fails, its row says why.
- **Hold phone notifications while you're at the computer.** Stops, approvals
  and asks wait while you are at your computer. They go to the phone once you
  have been away past the idle limit. Pushes you already handled are dropped.
  The switch is in Settings → Phones and is on by default. Turning it off sends
  what is held. Long notes are now cut to fit instead of failing to send, and a
  newer note replaces the older one for the same session or ask.
- **The Attn Stack: optional slash skills for your agents.** Settings → Skills
  installs attn-workflow and, if you turn it on, the Attn Stack's skills:
  `a-discuss`, `a-align`, `a-plan`, `a-prototype`, `a-debug`, `a-correct`,
  `a-reframe`, `a-sharpen` and `a-reflect`. They run only when you type them
  (`/a-plan` in Claude Code, `$a-plan` in Codex). Outposts install or remove
  them when you change the setting. `attn workflow install` installs
  attn-workflow alone.
- **Settings → Decision manages the attention supervisor's models.** While the
  attention supervisor is on, this page lists your providers and their routing
  order, tests each model, and imports a brout `config.toml`. `attn brout
  show`, `apply` and `test` do the same from the CLI.
- **⇧⌘B opens the desktop's browser tile with its address ready to type.** If
  the desktop has no browser tile, one docks beside the active tile. This
  includes a browser tile popped out into its own window. ⌘⇧-clicking a web
  link in a terminal opens it in the browser tile.
- **⌘-click opens an ask's links in your browser.** Hold ⌘ while you click a web
  link in an ask, in the Asks panel's markdown or seed tabs, or in a page shown
  there, and it opens in your default browser.
- **Code blocks in asks have a Copy code button.**
- **Seed slugs in terminals and documents open their seed.** A slug such as
  `seed-slug-links` is marked like a seed id: hover shows its card and ⌘-click
  opens it.
- **Change a seed's state from its page.** The state under a seed's title opens
  the moves out of it (park, harvest, wither, replant), as the board's card
  menu does.
- **Wake now and Cancel wait from the Garden.** A waiting seed offers Wake now
  and Cancel wait on its list row, its board card and its sheet. `attn seed
  wait --wake-now` does the same from the CLI. Supervisor notices now say Resume
  instead of Reopen.
- **⌘I gives the keyboard to a showing callout.** A callout that arrives while
  you type no longer takes the keyboard from the terminal.
- **Plugins can bring views, skills and MCP servers.** A plugin's skill scripts
  stay executable when attn installs them. In shared Codex, attn leaves out a
  plugin MCP server that has the same name as one in your own Codex config, and
  logs it, so your credentials never reach the plugin. `attn view restore
  --original` resets only a view that really is the plugin's.
- **Views can fold each item under its heading.** Use `::::each … foldable`.
  The Messages tile on Home uses it to fold each chat.
- **Experimental: machine health.** With Machine health on in
  Settings → Experimental, a title-bar button draws one bar per machine in its
  health color. ⇧⌘M opens a Machines tile with each machine's CPU, memory,
  agents and reach. The tile also lists processes, grouped by the agent that
  started them. You can filter the list as you type and stop a process with
  TERM, then KILL. `attn machine ls` and `attn machine ps` print the same.
- **Experimental: scripted tiles.** With Scripted tiles on, a view can draw its
  whole tile from a Luau script (`:::script file=…`). Boards you drag, charts
  you point at, live dashboards and small games all work this way. Each tile
  runs in its own sandbox with time and memory limits, runs only while you can
  see it, and redraws only when a value changes.
- **Experimental: agents can look at and try the views they build.** With views
  on, `view shot` hands the agent a picture of its tile in the same tool
  answer, in Claude Code and Sigma. `view press` sends keys, clicks and drags,
  and `--hover` moves the tile's pointer, all without touching your own pointer
  or keyboard. Agents now reach for a view when you ask to go through items,
  explore data or watch something. `view read` flags a `run=` line that names a
  file in the view's folder without `./`.
- **Experimental: work with a repository on whichever machine has it.** With
  the repository resolver on, the launcher lists each repository once across
  all your machines. Enter starts it on the least busy machine that has the
  chosen harness, or on the machine you pinned. → chooses a clone, a worktree
  or a new clone. ⌘P pins and ⌘D sets a default clone. `attn delegate --repo
  owner/name` finds the repository on the target machine or clones it there.
  The pull request picker shows a fresh clone's progress on the launch tile.
  Where the repository is your fork's upstream, the picker reuses your fork's
  clone.
- **Experimental: route delegations across machines.** With
  `delegation_routing_enabled` on, a delegation goes `here`, `auto` (the least
  busy machine that can take it), to a named machine, or to a group. Each
  delegation's result names the machine it went to and why. Set the routing for
  new delegations from the Machines tile (⌥R), and for one agent's chain from
  the palette or with `attn session routing`. An agent's header shows
  `delegates → X`. Settings → Machines edits each machine's groups.

### Changed
- **Notebook notes read like a manuscript.** Notes are set in Literata at a
  comfortable measure, and inline code in IBM Plex Mono like fenced code.
  Markdown marks show only on the block you're editing, hung in the margin. The
  file tree stays hidden until you toggle it with ⌘\. It then also lists the
  note's headings under "On this page".
- **Notebook notes are live documents.** Your typing and an agent's writes to
  the same note merge as they happen, with no save conflicts. Undo only undoes
  your own steps. Edits you make while disconnected survive the reconnect. The
  caret stays put when another writer replaces text in front of it. Typing
  attn hasn't confirmed is never lost silently: if it can't land, attn says so
  and keeps the text reachable.
- **Presence counts input anywhere on your computer.** attn now reads your
  computer's idle time and screen lock. Typing in another app keeps you
  present, and locking the screen makes you away at once. The idle limit's
  minimum is now 60 seconds.
- **Mail to an agent you stopped goes through after 5 minutes.** attn's own
  messages (agent mail, ask answers, quick captures) wait after you press Esc.
  They go in after your next prompt, or 5 minutes after the stop, whichever
  comes first. Before, Claude Code could hold them until you typed again.
- **The model picker is three columns: source, model, effort.** Search covers
  every source. Arrow keys move within and between columns. The Default row
  names the model's default effort. Claude and each chat provider show their
  official marks. The chat strip names the model the way the chip does,
  "Opus 5.5 · high" instead of "opus · high".
- **Settings → Background agents lists providers, not programs.** Pick None,
  Claude, ChatGPT and so on. attn runs the provider on Sigma when Sigma is on
  and signed in, and otherwise on the installed CLI. Providers that can't
  answer a one-shot call, such as Antigravity, aren't offered.
- **Agents always get attn's tools.** The Agent tools setting is gone, and a
  stored value for it is deleted. Every agent now calls attn through its tools,
  which have been reshaped to fit how agents call them. Agents get only the
  seed section they ask for, and durations accept days (`7d`).
- **Asks are grouped under the agent that holds them.** The Asks sheet and the
  Asks rail both group asks by agent, and the sheet shows each agent's byline.
  Rows are compact. Snoozed and replied asks sit at the foot of the list. Once
  the last open ask is answered, the sheet says "All answered."
- **Tables, pictures and diagrams use the room they have.** In the asks sheet
  and on seed pages they span the whole column while prose keeps its measure.
  Diagrams are laid out for their block's width, so a wide flowchart stays left
  to right on a wide window. With the reference panel open, the question and
  the panel split the room evenly.
- **Shell blocks in asks must name their machine.** Agents must write
  ```` ```sh <machine>:<folder> ````, so "Open in terminal" opens on the
  machine the command is meant for, not where the agent happens to run.
- **Tile looks have names and a setting: island tiles and flush tiles.** With
  views on, Home always uses island tiles. Settings → General picks the look
  for other desktops. Island tiles now sit on the sidebar's ground with a
  hairline edge. The sidebar and title-bar lines drop against them, and they no
  longer show the spotlight's corner marks.
- **Moving rows no longer show through each other.** Dragging a shelf entry,
  closing a tile, and hiding or showing the sidebar no longer draw one label
  through another. The sidebar now slides in over the rail.
- **Views show their last values at once.** A view with a `run=` source no
  longer draws empty when you return to its desktop or after a daemon restart.
- **attn uses about 14 MiB less memory at rest.** The app's UI toolkit is
  rebuilt on upstream Rune. A focused field's caret now blinks, and stops
  blinking after a minute idle.
- **Each machine has its own projects folder.** `projects_directory` is a
  machine setting, so an outpost no longer reads the home's path.
- **Notices about an agent's work reach it even when it is closed.** An agent
  closed while it waits on its seed still gets these notices, and each one ends
  its wait. A delegation whose agent fails to launch leaves a note on its seed
  that says how to retry.
- **Phone and outpost links are post-quantum.** The phone link now mixes
  ML-KEM-768 into every handshake. Phone notifications are encrypted with a key
  sent over that link, and phones on older builds keep working until they
  update. Outposts move to an ML-DSA-65 host key and re-pin automatically, with
  no re-pairing. If you roll an outpost back to an older build afterwards, you
  have to re-pair it.
- **attn's data files are readable by you alone.** The data and backup folders
  are now 0700, and the database files 0600.
- **attn needs Sigma protocol 7.** attn refuses an older Sigma by name instead
  of misreading it.

### Fixed
- **Messages reach Claude sessions running a /goal.** A /goal kept Claude's
  turn going for hours, so Quick Captures, ask answers and annotations waited
  in the band. Once the goal's first check comes back unmet, attn types them in
  and Claude takes them at its next tool call. Agent mail still waits for the
  turn to end.
- **A steer to a working agent arrives during its turn.** A steer could wait
  for the turn's end even though the app showed the agent working. `agent msg`
  also sometimes reported a delivered steer as "notified".
- **Keys typed right after a desktop switch reach the desktop you switched
  to.** Before, they went to the desktop you left, or nowhere. If keys are
  dropped, the window says so.
- **The attention supervisor surfaces stuck agents again.** An agent stuck on
  a foreground tool, on a notice nobody answered, or on a wait of 4 hours or
  more opens a turn again. Turning the supervisor on now judges resting
  sessions right away. Its next notice also keeps the agent's last answer,
  which an instant reply to a wait notice could drop.
- **An ask answer stuck on "Sending…" can be sent again.** After 10 seconds
  without a reply, Send comes back. A late reply still lands, and a retried
  follow-up is delivered once.
- **The Notebook caret handles right-to-left text.** Alt+Left and Alt+Right
  move by word in the direction the arrow points. Alt+Backspace deletes one
  word even where the text changes direction. Right-to-left headings, lists,
  tasks and quotes hang their marks to the right of the text.
- **Up and Down keep the column you're in.** After you moved the caret and came
  back, Up and Down could jump to an old column.
- **⌘V pastes into a terminal opened from an ask and into Settings shells.**
- **Dragging to select in terminal programs that track the mouse copies
  again.** The release now names the button that was pressed.
- **Animations stay smooth on ProMotion Macs at lower frame rates.** At 60 Hz,
  for example in Low Power Mode, under heat or in an unfocused window, frames
  used to alternate between 8 ms and 25 ms. They now land evenly.
- **Each desktop's browser tile shows its own page.** Before, the previous
  desktop's page could sit over the current one.
- **Escape closes a Garden opened during a profile switch.** The arriving empty
  desktop no longer takes the Garden's keyboard.
- **The desktop, queue and launcher are fixed in many small places.** Dragging
  onto folded tiles lands correctly. Arrange mode exits when you focus a tile.
  Hints skip folded tiles. Offline automation runs stay in the queue, and the
  launcher no longer ticks while hidden.
- **Tile headers no longer turn brown in themes other than attn's own.**
- **Slow plugins are no longer killed before they start.** attn stopped any
  plugin that hadn't connected within 5 s, so on a busy machine some plugins
  never came up. A start now has 60 s. A plugin that never connects is
  restarted, then parked with a notification.
- **Disabling a plugin on an outpost works.** `attn plugin disable` and
  `enable` on an outpost used to report success and change nothing. The
  setting now belongs to each machine.
- **Reloading a plugin session that crashed before its first turn keeps its
  opening prompt.**
- **Launches recover cleanly.** A retried worktree launch no longer misreads
  its own branch, and a failed launch waits for retry instead of reviving.
  Outposts resolve `~` paths and reuse an existing branch's worktree.
- **A delegate whose dispatcher closed before it started now launches.**
- **Outposts, fleet updates and home moves are sturdier.** Outposts with an
  apostrophe in their hostname connect. `--without` filters a fleet update
  correctly. Home moves no longer hang on a locked Linux keychain, and an app
  whose home is unreachable is told why instead of being dropped early. A home
  move keeps the conversations its wrap-up just closed, and is no longer
  refused at random because the Notebook briefly read as syncing.
- **The Processes tile copies commands intact and labels Stop correctly.**
  Multi-line arguments survive Copy. After a refused kill, the button still
  reads Force kill.
- **A view's command pressed right after starting its commands runs.** Before,
  it was sometimes refused.
- **The phone app keeps the field you're typing in above the keyboard.** This
  covers asks, written answers and seed notes. Multiline fields on iOS also
  grow as you type.
- **"Open in terminal" on macOS's built-in bash no longer types `00~`
  markers.**
- **Maximizing attn on WSLg no longer leaves the old window outline on
  screen.**
- **Experimental: runs too fast for attn to catch are no longer missed.** With
  `state_replay_enabled` on, a run that starts and ends between two state
  checks still delivers mail a stop held back.

### Removed
- **Crew members are no longer closed when you're away or sent cache
  heartbeats.** Every member now stays in session as the Chief does. The
  `crew.heartbeat_*`, `crew.away_*` and `crew.cache_ttl_seconds*` settings are
  gone.
- **The crew mail-start limit.** The `crew.mail_start_limit` and
  `crew.mail_start_window_seconds` settings are gone. Mail still starts a
  session for a crew member between sessions, and one unread item still starts
  at most three sessions.
- **The Ended waits list in the Sessions view.** Ended waits stay recorded on
  each seed's notes, in the journal and in the Ledger. Waiting keeps Wake now,
  Cancel, Resume here and Hand over.
- **The TypeSafe key setting is gone.** At start, attn converts a home's
  TypeSafe key into a TypeSafe routing entry in Settings → Decision.

<!-- changelog-commits: 31c226d41f98bb3f1733e0082166a6acf6e3aa2d..39a615f79275a8d724ab6ec5a57e99ae3a470f5e -->

---

## [2026-12-04]

### Added
- **The Attn Stack: skills you type by name.** Turn it on in
  **Settings → Skills**, then type `/a-discuss` in Claude Code or
  `$a-discuss` in Codex, followed by your request. `a-align`, `a-plan`,
  `a-prototype`, `a-debug` and `a-correct` start the other attn-workflow
  processes. `a-reframe` teaches you the expert words for what you are
  building and rewrites your description with them. `a-sharpen` makes a task
  deeper, not bigger, and rewrites its prompt so it can become a seed or a
  delegation brief. At the end of a session, `a-reflect` proposes a change
  for each lesson the session taught, from a check or a test down to a line
  of agent guidance, and edits nothing until you approve. Attn installs the skills beside attn-workflow for each
  harness and keeps each skill's folder matching its own copy while the Attn
  Stack is on, so keep your own files elsewhere. Turning it off removes the
  files Attn wrote. The Attn Stack needs the attn-workflow skill: **Install
  attn-workflow** on the same page, or `attn workflow install`, installs it
  without adding roles or turning delegation on.

## [2026-12-02]

### Added
- **Settings → Decision manages brout's providers and routing list.** While
  the attention supervisor is on, add, edit and remove providers, reorder the
  routing list, and see whether each model answers, from the app on any of
  your machines. A key or header value shows only as set. **Import
  config.toml…** applies a brout config file. The attention supervisor's row
  in **Settings → Experimental** says which model it decides with.

## [2026-12-01]

### Changed
- **The attention supervisor asks the models you list, not only TypeSafe.**
  Your home keeps one brout document, the same `config.toml` a brout you run
  reads: its providers and the routing list, in the order to try them.
  `attn brout apply <file>` replaces it, and the next decision uses it with
  no restart. `attn brout show` prints it with `true` in place of each key,
  and `attn brout test` asks each routing model one small question. brout's
  API on each machine serves while the list has an entry. The supervisor gives
  the list 5 seconds in all before it asks your harness's model.
- **A TypeSafe key you set becomes your home's first brout document.** It
  routes to `typesafe/jev-latest` with that key, and `brout.typesafe_key` is
  gone, with the TypeSafe key's field in **Settings → Experimental**.

## [2026-11-30]

### Added
- **Arrange mode moves, stacks and resizes tiles from the keyboard.** Press
  ⌥⌘M (Ctrl+Alt+M on Linux), or pick **Arrange tiles** in the palette. The
  active tile gets a dashed outline, the others dim, and a hint bar lists the
  keys. ↑ ↓ move the tile within its stack. ← → stack or unstack it toward
  that side. Shift with an arrow resizes it one step. A folds the stack into
  an accordion, where the tile you're on takes the height and the others fold
  to one line. 0 shares the stack evenly. Esc, Return or a click in a terminal
  ends the mode, and every move also has its own palette row.
- **Each desktop can have its own tile width.** Fewer and More tiles now change
  only the current desktop. **Use the default tile width** in the palette puts
  it back. A new desktop starts from the default in **Settings → Appearance**.
- **Agents wait with `attn seed wait`, and the wait always has a deadline.**
  A wait wakes the agent tending the seed even after its session closed:
  - at the deadline;
  - on a message to the seed or an answer to its ask;
  - on a pull request update (`--pr`);
  - when a seed named with `--seed-closes` closes;
  - on news about the seed or a direct child, such as its last child closing.

  attn refuses a wait it already knows can't wake the agent, and shows
  "wake at risk" on the Garden marker and the agent card when that changes
  later.
- **You can see and end every wait.** The phone's queue gains a Waiting
  section with **Wake now** and **Cancel**, with the waits that ended in the
  last day below it. Tap a wait to open its seed, which shows the wait's
  status and the same controls, and says what to do on the computer when the
  wait can't resume. With Views on, Home's Sessions view has the same
  section.
- **Right-click a link to copy it or open it in your browser.** In an ask, a
  document, a seed's body or notes, a crew letter or a review, right-clicking
  a link offers **Open link**, **Open in default browser** for a web link, and
  **Copy link**. Copy link on a file a seed names copies that file's full
  path, the same file Open link finds. A left click opens the link as before,
  so an ask's web link still opens in the Asks panel's page.
- **Sigma sessions open as a chat.** Sigma no longer has a terminal
  interface, so a Sigma session now shows in a chat tile drawn by attn. The
  tile shows your messages, answers as they stream, reasoning, and tool calls
  with their status, diffs and output. A run's calls fold into one row that
  you can open. A strip underneath shows status, approvals, queued input,
  jobs, model and tokens. You can read it all from the keyboard: Up/Down or
  j/k, Enter or Space to open a row, Home/End or gg/G, and Page Up/Down. A
  chat you opened before shows at once, and older history loads in the
  background without moving your place. Chats stay current on slow or
  dropping links, and also for Sigma running on another machine. When that
  machine becomes unreachable, the tile keeps what it showed, marks it as
  not live, and catches up once the machine is back. Sigma sessions started
  before this release open as chats.
- **Talk to a Sigma chat from its tile.** Type while the tile has the
  keyboard and press Return to send. Words sent while the agent works steer
  it. Escape stops a run and puts your waiting words back in the composer,
  even if the connection dropped before the stop was answered. Ctrl+Return
  continues a run that ended without an answer. When the chat asks to run
  something, Return allows it and Escape denies it. While you are writing, a
  Return finishes your message and never approves the call. Ctrl+Shift+M
  opens the model and effort picker. You can also type a model the server
  accepts but doesn't list, such as `claude/default`. A new chat starts on
  the model and effort you last picked in any chat of that harness.
- **Automations can message a crew member.** An automation with
  `member: <name>` puts each run in that member's mailbox instead of starting
  a new agent. It rings the member if it's in session, or starts a session
  for it.
- **Claude Code automations can use an advisor model.** Set `advisor: opus`
  in the launch, or pick **Advisor** under "Runs as" in the form, and a Sonnet
  run can consult Opus. The setting applies only to that automation's agent,
  never to your own Claude Code settings.
- **`attn model log` lists every model call attn makes.** Titles, the
  classifier, the attention supervisor and paired senders all appear, with a
  TASK column, `--task` to filter, and the cost. A cost attn worked out from
  the tokens is marked `~`. The log shows the newest 100 calls, or every call
  in a stretch of time with `--since`.
- **Settings → Costs shows what attn's own model calls cost.** attn calls
  models itself: to classify state, title sessions, write activity lines,
  run the attention supervisor, and serve paired senders. The Costs page
  under Settings → Agents totals those calls by task over 1, 7 or 30 days.
  A `*` marks costs that couldn't be priced. The runs that the supervisor's
  notices started are listed apart from those calls. The page shows while
  the experimental attention supervisor is on. `attn model costs` prints
  the same totals. A run that ends because the agent closes itself is now
  counted too.
- **Secret settings stay out of sight.** Only the home's daemon reads a
  secret setting's value, and everything else shows only whether it's set.
  attn keeps the value in the macOS Keychain or a Linux Secret Service when it
  finds one, and in its own database otherwise. `attn settings set <key> -`
  reads the value from stdin. The first secret is the TypeSafe key.
- **Views let agents build tiles you work in (experimental).** With Views on
  in **Settings → Experimental**, an agent can write a view: a markdown file
  that `attn open` draws natively, part by part. A view can hold lists,
  tables, charts, status, step-through checks and audio clips. You answer its
  questions by keys, your drafts survive restarts, and Send hands the answers
  back to the agent. Commands a view runs wait until you press r. Agents can
  keep views with versions, give one a store of items, and change Home's
  built-in views at your request.
- **Home becomes a desktop of views (experimental).** With Views on, Home is a
  desktop at the top of your list holding the attn, Sessions and Pull requests
  views. You can rearrange it and put it back with **Put Home back to its
  default**.
- **The attention supervisor finds agents that need you (experimental).** With
  `attention_supervisor` on, attn checks an agent 15 minutes after it stops
  quietly. It also checks agents stuck on a background wait at 20 minutes,
  60 minutes and 4 hours. Rules decide first. When they can't, a small model on
  your harness account decides, or TypeSafe if you set its key in
  **Settings → Experimental**.
  - When an agent needs you, its turn opens with a reason chip on its tile.
  - A stuck wait gets a notice in the agent's inbox first, and a delegate's
    dispatcher is asked before you are.
  - An agent with nothing left to do is marked finished and closes when you
    settle it. The notifications panel says why, with **Reopen**.

  `attn state explain` prints the latest verdict. While the setting is off,
  the supervisor asks no model at all.
- **Programs on your machines can use brout's API with the home's TypeSafe
  key.** While the home has a key, every attn machine serves the API on
  `127.0.0.1:7979`, and outposts forward to the home. Set `brout.listen` to
  `off` to stop it. The new Using brout guide page covers setup.
- **The phone app runs on Android, and the iPhone app is rebuilt natively.**
  Android testers install it through Firebase App Distribution, and each new
  build reaches them there. The iPhone app is now the same app and still
  installs from TestFlight, as an update that keeps your pairings. A
  notification tap opens the ask or session it names, and asks render
  diagrams. On both phones the app follows the system's dark mode, and on
  Android the status bar icons stay readable over light and dark pages.
- **Swipe back on the iPhone with the previous screen in view.** On a
  session, an ask, a seed or a full-screen image, a swipe from the left edge
  does what the ‹ button does. The page follows your finger with the screen
  you came from underneath, and it springs back if you let go before halfway.
  The screens you leave stay as they were: going back finds the Garden at the
  same rows, and a plot keeps the move you were drafting. On Android, Back
  goes back the same way, and on a tab's first screen it leaves the app.

### Changed
- **Self-update is no longer experimental, and it has no switch.** Every
  install shows **Settings → Updates** and offers **Update attn** in the app
  and the command palette wherever attn can update itself, with nothing to
  turn on first. A home that had turned it off gets it too. `make install` on
  an instance whose daemon is running now installs through the update run,
  staging the outposts first, wherever that run applies.
- **A new release shows up in your notifications.** Each newer release appears
  once in the notification feed with an **Update** button. **Settings →
  Updates** names it: "Update to 0.17.0".
- **`make install` keeps your outposts online until the restart.** The home
  stages every outpost while it still runs the old build, so outposts are
  offline only for the home's restart. Run on a machine that dials its home,
  it stages the home and the home's outposts before anything switches.
- **Outposts, Remote home and Code review are no longer experimental, and they
  have no switch.** Every home connects to the outposts you add in
  **Settings → Machines** with nothing to turn on first. A machine the home
  can't reach joins it with `attn enrollment join`, and `attn home move` or
  **Make home** moves the home to a connected outpost. Agents can always
  present a change as a review document, and `attn review` and `attn nav`
  always answer. A home that had turned any of the three off gets it too.
- **Usage analytics is no longer experimental.** It stays off until you turn
  it on, now with the switch at the top of **Settings → Analytics** instead of
  **Settings → Experimental**. A home that had it on keeps it on.
- **The new launcher is the only way to start an agent.** ⌘N, ⌘T and an empty
  desktop open it, and it closes as soon as you press Enter. A tips card shows
  its moves on first use. ? in an empty field and **Launcher tips** in the
  palette bring the card back.
- **A new agent's tile appears the moment you start it.** If the start takes
  more than a second, the tile lists its steps: reaching the machine, making
  the worktree, running hooks, starting the agent. If a step fails, the tile
  shows the error and offers:
  - **Retry** (Enter);
  - **Change…** (C), which reopens the launcher filled from that start;
  - **Open terminal** (T), which opens a shell where the start was working;
  - **Close** (Esc), which removes the worktree the start made.

  The tile says what Close will remove before you press it. Opening a pull
  request in a worktree shows on its tile too, and the phone shows a starting
  agent's step on its row.
- **A delegation chain keeps a closed agent in its place.** When an agent in
  the middle of a chain closes while agents below it still work, it stays as a
  quiet "closed" row in the chain popover and in `attn session list --tree`,
  and Enter resumes it.
- **The Sessions ledger lists conversations and says who closed them.** Closed
  shells, which could never be resumed, no longer fill the ledger. A session
  that exited on its own now reads "closed by itself" instead of naming its
  own label as the closer.
- **Stacked tiles can be any height.** The 320-point minimum is gone. A
  divider stops where the tile's header stays whole, and letting go keeps the
  other tiles where they were. **Equalize stacked tiles** (⌘⌥0, or a
  double-click on the divider) evens the stack out again.
- **A home move wraps up your agents first.** Before it moves, the home asks
  each crew member in session to hand off and waits for running automations,
  which you can stop from the move's list. It holds the scheduler until the
  move ends, then tells the Chief what it stopped. The band and `attn home
  move` show how far the copy has come, and the copy is compressed, so it
  takes a fraction of the time.
- **After a move, attn lists the paths that don't work on the new home.**
  Each path appears in three places: the move's checks, a fix list in
  **Settings → Machines**, and `attn home paths`. This covers crew folders,
  automation folders and the projects folder. Fix each path with **Choose
  folder…**, or hand the whole list to an agent or crew member with **Fix
  with an agent…** or `attn home fix`. When a move check fails for a reason a
  command fixes, **Open in terminal** opens a shell on the target with that
  command typed.
- **The Asks panel reads as a column of the Asks sheet.** It has no frame of
  its own, its header lines up with the question's, and terminals and pages
  sit inset with their controls on the Send footer's line.
- **attn needs a Sigma server that speaks protocol 3.** attn refuses an
  older Sigma server left running, with a message that names the process
  to stop, and starts a new server the next time you use Sigma. Update
  attn and Sigma together on every machine.
- **Busy sessions send far fewer usage updates.** A session's first usage
  change goes out at once, then at most one update every 30 seconds. This
  cut the daemon's event traffic by more than half on a busy day. These
  updates are no longer uploaded to analytics, because each run's record
  already carries its tokens and cost.
- **attn has a new logo, app icon and banner.**
- **The daemon download is much smaller.** attnd no longer ships its debug
  info, which roughly halves the Linux binary. Crash tracebacks are
  unchanged.

### Fixed
- **Agents no longer inherit the environment of whoever started the daemon.**
  A daemon started from a terminal, `make install` or an agent's shell no
  longer passes that shell's environment, such as an agent's messaging socket,
  to the agents it starts. Agents get the login shell's environment, as when
  the app starts the daemon.
- **Update attn works from a Mac whose home is a Linux machine.** The home no
  longer refuses with "attn cannot update itself here". The Mac builds
  origin's `main`, updates the home and its outposts to it, then installs it.
  `attn update request` from an agent at such a home works too.
- **A new shell's tile is never blank.** The daemon sometimes told the app
  about a new pane before the session in it. The shell then stayed blank,
  and splits pressed on it were dropped. The session now always arrives
  first.
- **Keys typed into a starting tile reach its terminal.** Anything you type
  while a new shell or agent starts is now held and delivered once the
  terminal is ready, even if you switch desktops or pop the tile out in the
  meantime. If the start fails, the keys are dropped.
- **Open in terminal on an ask's command opens the shell.** It used to show
  "Failed to attach PTY: session not found" when the shell ran on the app's
  own machine while the home ran elsewhere.
- **Sessions started into a new worktree get their title again.** The
  launcher had named them after the repository as if you'd typed it, so attn
  never titled them from the first prompt.
- **The app stays connected while a busy daemon catches up.** After a home
  move or a start on a large database, the app's connection alert no longer
  flashes on and off. A link that dies without closing is noticed within
  seconds instead of up to 40.
- **The app built from source stays open on Windows under WSLg.** On WSLg's
  Wayland desktop, the app quit about 2 seconds after opening because its
  window decorations crashed WSLg's compositor. It now stays up. If the app
  loses its display server, the error now says so instead of "Exit Failure:
  1". On Linux, `make install` also warns when libxkbcommon-x11 is missing,
  because without it the app opens no window over X11.
- **The queue bar's text no longer overlaps when the sidebar is hidden.** The
  waiting pill's count and crumbs stay inside the pill.
- **The Asks list's section headers keep their first letter.** They no longer
  read "NOOZED" and "EPLIED IN THE LAST DAY".
- **`attn crew set --home` can repoint a member whose home folder is
  missing.** Before, such a member could neither hand off nor be closed.
- **A double tap on the phone's terminal takes it back to the latest
  output.** In a Claude Code session you had scrolled back, the double tap
  used to leave it partly scrolled up. It now sends the key that scrolls
  Claude Code to the bottom, and your draft stays. This needs an updated home.
- **The phone's Garden tab opens at once.** On a large garden, tapping
  Garden could freeze for half a second with no feedback. The tab now draws
  only the rows on screen, and on a 600-seed garden it opens in about 12 ms
  instead of 445 ms.
- **The phone's tab bar reaches the bottom edge of the screen.** On an
  iPhone with a home indicator, and on Android, the tab bar sat a strip above
  the bottom edge, with the page colour showing beneath it. Its background
  now runs to the edge, and its labels stay clear of the home indicator.
- **Forget on the phone stops that home's notifications.** Forget now revokes
  the pairing on the home and clears that pairing's composer drafts. If the
  home can't be reached, the phone says that notifications will keep coming.
  A command the home couldn't read no longer looks to the phone like the
  pairing ended, and Forget no longer drops the home's reply or leaves a
  stale warning behind.
- **Several smaller fixes in the phone app.** A session whose launch failed
  shows its error and disables Send instead of reading "launching". Copy
  under an ask's command now says whether it worked. The keyboard closes when
  you move to another screen.

### Removed
- **`attn seed standby` and `attn seed remind` are gone.** `attn seed wait`
  replaces both, and existing standbys and reminders become waits when you
  update.
- **The classic new-session picker is gone.** The new launcher replaces it.
  The picker's Ctrl+R name reroll, its r refresh and its number keys for rows
  don't carry over.

<!-- changelog-commits: 9cc02060889ca1d19a5912a0c5adbeccfb333845..bfb224469d403775f16bec08212d7095ab8214c0 -->

<!-- changelog-commits: bfb224469d403775f16bec08212d7095ab8214c0..31c226d41f98bb3f1733e0082166a6acf6e3aa2d -->

---

## [2026-11-28]

### Added
- **A fork shows a notice that opens its original beside it.** After Codex
  `/fork`, Sigma `/fork` or Claude Code `/branch`, attn still follows the
  harness to the new conversation. The fork's tile now reads "Forked from
  …" and offers **Open original beside this**. The original then opens in
  the next column with the keyboard in it. Dismiss the notice and it is gone
  from every window, including after an app restart. The palette offers both
  actions for the active tile. `/new`, `/clear`, `/resume`, Codex `/side` and
  Claude's background `/fork` leave no notice.
- **An ask's commands open in a terminal beside the question.** Each shell
  code block in an ask now has **Open in terminal**, or `t` for the first
  one, and shows the machine and folder it runs in. This includes blocks
  inside lists and quotes. The command arrives typed but not run, and a block
  of several lines keeps its lines when the shell supports bracketed paste.
  While a command runs, Send reads **Send and stop**. **Move to desktop**
  gives the shell a tile of its own. When the ask closes, its shells end. On
  the phone, each command shows **Copy** and where it runs. Agents now offer
  commands this way.
- **Asks fill the window, with a panel for what an ask links to.** Asks now
  opens under the title bar like the Notebook. A seed or markdown file that
  an ask links to opens in a tab beside the question, read from the machine
  the link names. On macOS, web pages open there too. The tabs look like the
  shelf. ⌘⇧] and ⌘⇧[ move between them, and ⌘W closes one. Holding ⌘L
  (Ctrl+Shift+L on Linux) labels the ask's files, links and commands as well
  as its ids.
- **Seed tiles and the Garden read with vim keys, and seeds have find.**
  A seed tile takes the same reading keys as a markdown tile. Its find bar
  (`/` in vim mode, ⌘F always) searches the seed's plan. In the Garden, j, k,
  gg and G walk the list, `/` goes to search, and l or Enter hands the keys to
  the open seed. Your saved shortcuts still win over vim keys.
- **Open the agent's stake from the command palette.** While the agent on
  screen has a stake, the palette offers "Open <agent>'s stake". It opens the
  seed in a tile beside the agent with the keyboard in it, or focuses the
  tile already open.
- **Cycle profiles by holding ⌘⇧ and tapping U.** It works like ⌘Tab: each U
  moves to the next profile, and letting go switches to it. Escape cancels.
  It also works from a popped-out tile. On Linux the chord is Ctrl+Alt+U.
- **Experimental: run the home on another machine.** Behind **Remote home**
  in Settings → Experimental, a machine without sshd, such as a laptop, can
  join a home with `attn enrollment join`. Its app then reaches the home
  through its own daemon. That machine's own terminals stay fast and usable
  while the home is away. Opening files and folders works on the right
  machine. Installing a build updates the home and its outposts. `attn home
  move`, or **Move home here** in Settings → Machines, moves the home role to
  a connected outpost without losing anything, and `attn home rollback` undoes
  it.
- **Experimental: show Sessions, Pull requests or attn's line in a tile.**
  Behind `views_enabled`, the palette puts any of Home's three views on the
  current desktop. Every control works there as it does on Home.

### Changed
- **The desktop sidebar is quieter, and automations gather in one place.**
  Crew members are compact pills and empty desktops fold away. The desktop an
  automation or crew member launches into by default is now temporary. attn
  removes it shortly after it empties, unless you named it, gave it a slot or
  shared it. Automation runs, with the agents they delegate to and the shells
  they split, sit together under one Automations section. Finished runs fold
  behind a disclosure. Runs on an outpost that is offline stay visible but
  are skipped when you jump to the next waiting run. Queue flow uses the same
  Crew pills and flat Automations list.
- **Review documents take vim keys, and code navigation moved to gd, gr and
  K.** j/k, h/l, [[/]], Ctrl-d/Ctrl-u, gg/G and V now work in a review
  whether or not vim mode is on. Arrow, page, Home and End keys do the same
  things. Code navigation moved from f, r and h to gd, gr and K, so h and l
  are free to step. ⌘, Ctrl and Alt arrows reach the app's shortcuts again.
- **Settings → Outposts is now Settings → Machines.** It lists the home's
  machine, this machine and each outpost, with one status line each. Only the
  chosen row shows its buttons. U updates it and D opens its details.
- **A machine name means the same thing everywhere.** `--host`, `delegate
  --host`, bed repo paths and the launcher all read names the same way. Case
  doesn't matter, an id works, and `home` always means the home. A name two
  machines share is refused, and the error lists both ids. Adding or joining
  a machine refuses `home` and names already taken. `attn enrollment join
  --name` gets you past a taken hostname.
- **The tile follows Claude Code's `/branch` right away.** The branch takes
  the tile as soon as `/branch` runs. The original closes into the Ledger
  with its history. `/resume` back brings it into the tile again.
- **Seed search answers with short rows.** Search results and similar-seed
  lists no longer carry each seed's full body. An agent searching a large
  garden used to get nothing back because the result was too big. `attn seed
  search` prints the same as before.

### Fixed
- **Reloading a terminal no longer ends it when the shared terminal host is
  missing.** A reload, the context-cap reload and a shared Codex restart now
  check for a usable host before stopping anything. If there is none, attn
  refuses with how to fix it, and the terminal or Codex server keeps running.
- **Removing an outpost stops it promptly.** Notebook sync stopped slowly
  while a large Notebook was still syncing. Remove then gave up with "could
  not stop it over ssh" and left the outpost's daemon running.
- **An outpost's Notebook sync state stays current.** `notebook_sync_state`
  on an outpost could stay at `first_sync` or `syncing` long after the home
  counted it in sync. The outpost row could also say "in sync" while the
  machine was disconnected.
- **The Garden keeps closed history current and keeps your place.** Archived
  pages refresh when the garden changes, and the reader stays where it was
  through a refresh. Folded plot lanes count only their direct children.
  Crew's planted-seed rows stay up to date, and open archived seed previews
  show edits.
- **Markdown find opens folded sections to show a match.** A match inside a
  collapsed details block is revealed before attn scrolls to it. Saved
  shortcuts now win over Markdown vim keys.
- **The palette from a popped-out tile acts on that tile.** Entries such as
  Mark as priority and Pop out tile used to act on the main window's active
  tile instead.
- **A new editor tile's finder keeps the keyboard.** When the app was slow to
  hear back, opening an editor tile could leave its finder open but deaf to
  typing and Escape.
- **Dragging a desktop in the sidebar keeps folded desktops in their order.**
  The Chief's session also stays reachable while its settings save.
- **An outpost session's transcript stays readable after it closes.** Codex
  could archive the transcript between attn finding it and reading it,
  leaving "The target transcript is unavailable".
- **A CLI older than its daemon says the command ran.** When the CLI can't
  read a successful reply, it now says the change was made and that its
  protocol is out of date. Before, it printed a decode error, and retrying
  `seed plant` planted a duplicate.

### Removed
- **attn runs every terminal in the shared terminal host.** Before updating,
  close any terminal still running in a dedicated worker. If you're unsure
  where a terminal runs, close it before updating. On v0.15.0, you can move
  an open agent session to the shared host by reloading it before you update.
  First turn on **Shared terminal host** in **Settings → Agents and models**.
  Run `attn settings get pty_shared_host_active` on the machine where the
  session runs, and reload the session once it prints `true`. If you already
  updated with a terminal still in a dedicated worker, the old program may
  still be running. End it before recovering the session, or two agents will
  run on the same conversation. The **Shared terminal host** switch is gone.
  On a machine without the host, a new terminal fails with how to get it.
- **The Direct agent launches setting is gone.** Every agent now starts
  directly as its harness's own command. Agents a previous release started
  keep running, and reloading one starts it directly. `attn -s` typed in a
  shell still opens the app.

<!-- changelog-commits: 639d8c06c18276edfce9bd712bd394f628f49a25..9cc02060889ca1d19a5912a0c5adbeccfb333845 -->

---

## [2026-11-26]

### Added
- **Agents can use attn through tools instead of the shell (experimental).**
  Turn on Agent tools in Settings → Experimental. Claude Code, Codex and plugin
  harnesses that ask for them then get a few tools that run short scripts of
  attn commands. The commands cover seeds, agents, sessions, pull requests,
  terminals, the browser, reviews, asks, crew and automations. Scripts that
  read, record notes and check reports, or ask you a question run without a
  permission prompt. A script that acts, such as running a terminal or
  closing an agent, is still judged first or asks you. A call acts as the
  session that made it, also on an outpost, and a refusal tells the agent
  what to call next. The delegate tool waits for the new agent to start, and
  says if the agent is stuck at a folder-trust question.
- **Sigma is built into attn (experimental).** Turn on Sigma in Settings →
  Experimental and Sigma sessions run without the attn-sigma plugin. They
  take messages while they work, compact on close, and run on outposts, as
  crew members, as the Chief and in automations. They show their transcript,
  last reply, title, usage, cost, recent files and pull requests. A Sigma
  worker opens as its own tile beside its parent. Its edits, pull requests
  and spend, like those of other subagents, count toward the parent session.
  Sigma can also title sessions, classify stops and run the activity line,
  the Garden advisor and dictation. With Auto-approve on, the default, a new
  Sigma conversation approves every call, and Settings says so. Open Sigma
  sessions keep working if you turn the setting off.
- **Paired programs can ask a model through attn.** `attn model call` reads
  a sender's token and one JSON request on stdin, and answers with one JSON
  line holding the model's text. The call runs with no tools. attn keeps a
  paused Claude process ready, so a call waits only for the model, and the
  paused process uses no CPU. On Codex a call takes about 3 seconds when the
  profile's shared Codex server is running. The `model_calls.agent` and
  `model_calls.model` settings fill in whatever a request leaves out.
- **`attn model log` lists the model calls your programs made.** Each row
  says who called, which model answered, how long it took, and the tokens and
  cost. It never records what was asked or answered. Rows are kept for 30
  days, and deleting a profile deletes its log.
- **Every agent has a short id like `ag-7yd2rk`.** The CLI, the inbox,
  headers and cards show it instead of a long UUID. Every session command
  accepts the short id, the full id or any unique prefix, and finds closed
  sessions too. ⌘K, the Ledger and Conversations find an agent by its id.
- **Agent and seed ids on screen are links.** In terminals, documents,
  reviews, seed text, crew letters and asks, attn marks the ids it knows. A
  live agent's id shows its role icon. Rest the pointer on an id to see its
  card, and ⌘-click to open it: a live agent directly, a closed agent's card
  with Resume, or a seed as a tile. Copying still gives you the plain text,
  and ids inside code and commit hashes stay plain.
- **Hold ⌘L to jump to any id on screen.** While you hold ⌘L (Ctrl+Shift+L
  on Linux), every agent and seed id in view gets a letter. Type the letter
  to open that id's card with the keyboard in it. Settings → Appearance → Id
  Labels picks Lantern, which lights the ids up, or Name in place, which
  writes each agent's name over its id.
- **Tell an agent to message another by name.** Session commands accept a
  live session's full name, ignoring case. If several sessions share it, the
  command refuses and lists each one with its short id and state.
- **Agents can steer or interrupt a working agent.** `attn agent msg
  --steer` adds a message to the agent's current turn. `--interrupt` stops
  the turn and makes the message the next prompt. `--as-user` sends the text
  as your own words. `attn agent msg-status` reports how each message was
  delivered.
- **Agents can update, follow up on, set deadlines for and oversee asks.**
  - `attn ask amend` adds to an open ask when the facts change. The ask
    keeps its place and your half-written answer, and the sheet shows each
    update.
  - `attn ask --re` links a follow-up to the earlier ask and shows the answer
    you gave before.
  - A one-choice question can say `Default: <choice> after <duration>`, and
    the sheet tells you when the agent will go with that choice.
  - `attn ask list` shows an agent its delegates' asks too, and the Chief
    sees every ask. `attn ask close <id> -m "<why>"` withdraws a delegate's
    ask and mails the reason to the asker.
- **Answers can carry files and conditions.** Paste files into an answer,
  drop them on the sheet or use Attach file. A `:::question-file` question
  asks you for a screenshot or file, and ⌘V attaches a copied image from
  anywhere in the sheet. When you pick a choice you can add a condition,
  such as "yes, but skip the VM step".
- **You can follow up on an ask you already answered.** A replied ask shows
  Follow up (`f`). ⌘↩ sends what you write to the agent that holds the ask
  now, and a notice says who got it.
- **A half-written answer survives restarts.** The daemon keeps your picks,
  conditions, notes and files for each open ask, so quitting the app or
  restarting the daemon no longer loses them.
- **An answer no agent would get can go to the Chief.** If an ask's agent
  has closed, or nobody tends its seed, the sheet and the phone say "No agent
  will get this answer". With a Chief in the profile, Send becomes Send to
  Chief.
- **Asks show formatting, links and wide diagrams.** Subjects, questions and
  choices show links, bold, italic and `code` on the desktop and the phone.
  A wide Mermaid diagram has Focus diagram to zoom and pan, and wide tables
  scroll sideways.
- **A delegate on standby stays visible under its dispatcher.** In the
  delegation chain and in `attn session list --tree`, it shows as a dormant
  row with what it waits for, and its own delegates stay nested under it.
  Its ask cards say that your answer will resume it.
- **The terminal draws images placed with Unicode placeholders.** Neovim's
  snacks.image and other tools that use kitty's placeholder cells now show
  their images and diagrams inline instead of rows of boxes. Images sent as a
  file path load too.
- **Read markdown tiles with vim keys, and search them with ⌘F.** With vim
  mode on, j/k, Ctrl-d/Ctrl-u and gg/G scroll, and ]] and [[ jump between
  headings. ⌘F (or / in vim mode) opens Document Find, and n/N step through
  matches.
- **Move any tile to another desktop.** Drag an agent onto a desktop chip,
  or drag a markdown, browser, seed or editor tile's row onto another
  desktop or "+ New desktop". "Move to desktop…" picks the destination from
  the keyboard.
- **Browser back, forward and zoom keys work inside a page.** When a page
  has the keyboard, ⌘[ and ⌘] go back and forward, and ⌘=, ⌘- and ⌘0 zoom
  the page, also when you rebind them.
- **New palette commands: cap an agent's context window, pop a tile out,
  and pick how the active tile stands out.** "Cap <agent>'s context window"
  makes a Claude or Codex agent compact at a token budget you choose. "Tile
  focus" switches between dim, rail and spotlight. A popped-out tile works
  as it does on a desktop: browser pages and annotations work there, and
  your draft follows the tile back.
- **⌘I gives the delegation chain and pull request popovers the keyboard.**
  Hovering a popover no longer takes your arrow keys, so typing in the
  terminal under it keeps working. ⌘I (Ctrl+Shift+I on Linux) opens or pins
  the popover, Tab switches between the two, and Esc gives the keyboard
  back.
- **The shortcut editor manages the dock.** A Dock section reorders or
  removes the dock's shortcuts, and a star pins any shortcut there.
- **Plugins can be installed, reloaded and updated in place.** `attn plugin
  install` takes a folder, a Git URL or a `.tgz`. `attn plugin reload` and
  `update`, and the buttons on a plugin's Settings card, restart a plugin
  without closing its sessions. If the new version doesn't connect, attn
  puts the previous one back.
- **Plugin harnesses can name sessions, report prompts and bring a logo.**
  Their sessions get automatic titles and turn accounting like the built-in
  harnesses, and the sidebar shows each harness by its registered name and
  logo. A plugin can name its skill folders, and attn installs attn-workflow
  there before an attn role launches. Plugin SDK 0.9.0 is published.
- **`/rename` inside Claude Code renames the session in attn.**
- **The Reviewer role reviews plans as well as changes.** Every finding
  points at evidence: a place in the code, a spike's result, or two parts of
  the plan that disagree. A doubt only building can settle comes back as a
  question with the spike that would answer it.
- **The app works with VoiceOver and the keyboard alone.** VoiceOver reads
  the terminal you type into, its state and its screen line by line, and
  speaks new output once it pauses. The notebook editor reads as an editable
  text area, lists announce the highlighted row, and Tab reaches every
  control in Quick Capture.
- **Text boxes can be dragged taller.** Notes, charters, prompts, answers
  and other multi-line fields have a resize grip in the corner.
- **Analytics records how the app performs.** While usage analytics is on,
  each sample holds the app's CPU time, frames drawn and frame times, and
  Settings → Analytics shows them.
- **Garden v2 (experimental).** Turn it on in Settings → Experimental to try
  curated beds, routing seeds to a bed by repository, a one-line pulse agents
  write about their work, and new List, Board and Dock views. While it's on,
  an agent can't close itself while it still tends growing seeds.

### Changed
- **attn's app is now the native app.** The app was rebuilt from scratch,
  and this release installs it in place of the old one. It has the same
  bundle id, so your data, settings and macOS permissions stay. It launches
  in about half a second instead of eight tenths and uses less CPU and
  memory, and typed keys echo within a few milliseconds even under load. It
  keeps attn's familiar look: outline icons, keycap shortcuts, framed
  buttons and scroll bars that only take room when needed. Browser tiles
  keep your sign-ins from the old app.
- **attn has new colours and two more schemes.** The default `attn` scheme
  takes its colours from the cat logo: quiet grays, magenta for an agent
  waiting for you, cyan for one at work, and a violet focus ring that you
  can tell apart from an error's red. The colours you had before are kept as
  Classic. Tokyo Night and Catppuccin Macchiato are new. Every scheme has
  clearer contrast for buttons, badges and idle agents. What's New walks you
  through the new look and has a button that switches back to Classic.
- **Sessions get full 24-bit color, and more of the app follows your
  scheme.** Claude Code used to round its theme to 256 colors unless the
  daemon happened to inherit `COLORTERM`. Code blocks, Mermaid diagrams,
  Quick Capture and annotation labels now follow the scheme. The colors
  guide explains how to match Claude Code to it. Contributed by Erika Saadi.
- **An agent waiting for your answer stays open.** An agent can't close,
  park or replant itself, or go on standby and close, while one of its asks
  is open. It asks, ends its turn, and stays where you can answer it.
- **Asks open in a centred sheet you can drive from the keyboard.** The side
  drawer is gone. The sheet lists asks beside a reading column and reopens
  on the ask you last had, or on the waiting ask of the agent on screen. The
  text is set at the document reader's size, and the note field and key
  list stay hidden until you press `n` or `?`.
  - `1`–`9` pick a choice, and ↓ and ↑ reach every choice, condition, Other
    and file, with Space to pick.
  - `q` quotes the selected text into your note, and `c` copies the whole
    ask as markdown.
  - `o` and `g` jump to the agent or to its seed in the Garden.
  - A condition is dropped when you pick another choice in a one-choice
    question.
- **The Asks button fills with the accent and pops when asks arrive or
  wait.** Settings control its motion and how often it reminds you.
- **Agents pick better visuals for their asks.** Agents are now taught to
  show a diagram for a flow, a table for a trade-off, and a screenshot for a
  layout. In measured runs they drew a diagram in 20 of 24 flow asks, up
  from none. An ask with an image that won't display is refused, and the
  error points the agent to a Mermaid block or a local image.
- **Claude Code gets your mid-turn messages as yours.** Since Claude Code
  2.1.326, a message added during a turn reached Claude as "not from the
  user", and auto mode didn't count it as your consent. attn now holds Quick
  Captures, ask answers and annotations until the turn ends, then sends them
  as your own prompt. A document annotation sent during a mid-turn
  permission question now reaches the agent, as terminal annotations did.
- **A calmer title bar with a Notebook button.** The title bar is 40 points
  tall with centred window buttons and frameless tool icons. Garden, ledger
  and automations light up while their panel is open.
- **The shelf names every column and shows which one you're in.** It lists
  the row's columns by name, frames the ones on screen and fills the current
  one. A stack shows as one pill, and a tile that needs you shows a dash. A
  click goes to a column without rearranging anything. When space runs
  short, columns fold into counts at the ends, and those that need you fold
  last.
- **⌘G shows your row of tiles in miniature.** The overview draws every tile
  of the current row small, with its real content. Arrows move a highlight,
  up and down past a column's end preview the desktops above and below, and
  Return lands on the highlight.
- **Home lists pull requests as dense rows, with the attention drawer's
  actions.** Each pull request is one line with its role (yours, a review
  request or a bot's), number, title and status. Its actions appear on the
  row under the pointer or the keyboard. Rows name the GitHub host when a
  repository spans more than one, and a band counts down while GitHub
  rate-limits attn.
- **The delegation chain and pull request popovers are simpler.** Both show
  one line per item. The picked agent shows its details below the list, and
  the picked pull request shows a verdict and only the checks that aren't
  passing yet.
- **Drawers and Settings open over the window instead of squeezing it.**
  Home and your tiles stay put behind the garden and automations drawers.
  The ledger, the notebook and the full garden fill the window below the
  title bar. Settings opens as a full-window dialog, and Manage crew is a
  page beside the sidebar that shows what each launch default resolves to.
- **The sidebar and queue are easier to scan.** Desktops read as headings
  with number chips, and the collapsed rail lists every desktop by number.
  The row in view has an orange bar, and the queue's sections have room
  between them.
- **Documents read better on wide tiles.** Paragraphs, lists and headings
  sit centred at a comfortable reading width. Tables, code, diagrams and
  images use the tile's full width. The notebook sets notes in a serif font.
- **The garden shows each seed's state at a glance.** Rows start with a
  colored state dot, and seed pages have a clear title, a plot progress bar
  and ruled sections.
- **Banners stand out and stay short.** Update, shared-Codex and outpost
  banners are tinted bars with a symbol for their kind, and only failures
  are solid red. A banner shows at most three lines of notes, and Details
  opens the full message, such as a failed outpost build's log.
- **Text is never smaller than 12 points.**
- **⌘P lists the files you're working on first and shows their machine.**
  A file's rank fades with time, so a file an agent just edited ranks above
  one edited often last week, and deleted files no longer appear. With
  outposts on, each row has a machine tag, and ⇥ shows one machine at a
  time. Each row says whether an agent edited the file or you opened it.
- **attn no longer picks a harness for you.** The new-session dialog
  preselects only the harness you last picked, and a bare `attn` starts it
  or opens the picker. The handover form, code navigation setup and PR
  worktrees ask you to choose, and `attn crew create` needs `--agent`.
- **The projects folder defaults to `~/projects`, and the theme to dark.**
  On a fresh home, Open PR clones into `~/projects` without asking first. An
  empty value restores a setting's default. If `~/projects/<name>` holds a
  different repository, opening a PR refuses and names it, instead of
  starting an agent on the wrong code.
- **Homes from before profiles finish their migration on their own.** At
  start, each old workspace keeps its desktop and everything launches, with
  no placement picker. A crew member with its own launch desktop no longer
  makes the migration roll back on every start.
- **Builders load the attn-workflow skill before they start.** Before this
  change, 10% to 72% of Builders loaded it, depending on the task. After it,
  the first 40 all did.
- **Plugin app servers use the new `attn-app-server-v2` protocol.** Plugin
  SDK 0.7.0 is a breaking release. attn refuses a server that still speaks
  protocol 1 and names the process to stop.
- **A pending automation run says why it hasn't been delivered.** Run lists
  show the last failure that will be retried, such as a failed fetch, and
  how many attempts failed.
- **PR watches report a GitHub outage only after 10 minutes.** A short
  network blip no longer wakes every watching agent.
- **Refusals show where you can see them.** A failed save or rejected
  setting scrolls into view at once. Leaving a field no longer scrolls you
  back to it.

### Fixed
- **A Mac home no longer keeps macOS directory services busy.** attn looked
  up outpost sessions' Linux paths on the Mac's own disk, which triggered the
  `/home` automount so often that opendirectoryd sat near 70% CPU. Paths
  from other machines now stay off the home's disk. A seed that is still
  open also keeps its outpost worktree after its agent's session is cleaned
  up.
- **Finished agents no longer show as working for up to 30 minutes.** Any
  running background task used to count as unfinished work. Now only work
  that ends on its own counts.
- **Claude Code's auto mode no longer refuses `attn agent list`.**
- **A Codex agent stuck at its folder-trust question shows as waiting for
  you,** not as an idle session.
- **Seed mail resumes an agent on standby right away.** An agent resumed in
  the last 5 minutes used to wait out the rest of them.
- **A Quick Capture to a new session arrives, names it, and its reply stays
  in the Queue.** A capture to a new Codex session used to wait unseen until
  you typed. Captures now name the session the way a typed first prompt
  does. Notifications that arrive after the reply no longer settle it before
  you've seen it.
- **Codex transcripts show your messages.** `attn session transcript`
  showed no user messages for current Codex versions, and `--follow` now
  keeps reading across a daemon restart.
- **`attn codex update` reports the version it installed, and shared Codex
  moves to it.**
- **You can see and end a closed session's pull request watches.** `attn pr
  ls`, `status`, `watch` and `unwatch --session` used to fail with "unknown
  session".
- **PR watches work on GitHub Enterprise.** Server hosts failed every
  readiness refresh, and Cloud hosts (`*.ghe.com`) and hosts with a custom
  `api_host` in `gh` now reach the right API.
- **An approved pull request whose branch is behind is no longer "Ready to
  merge".** The popover says "Approved" and that the branch is behind.
- **A crashed app server's replacement is no longer killed by the old
  server's exit.**
- **Reloading an exited Sigma or shared Codex session no longer leaves it
  stuck as idle.**
- **A Claude Code reload during an update no longer stops the session.**
- **New sessions write an activity line for their first turn on every
  harness.**
- **Plugin models whose id includes their provider launch correctly.**
- **Browser tiles no longer steal the keyboard.** A page's autofocus or an
  agent typing into a page used to pull you out of your terminal.
- **Arrow keys and Tab keep what you're on in view.** In short windows, the
  highlight in the picker, palettes, file opener and Notebook finder could
  move below the list, and Enter opened a row you couldn't see.
- **Small windows and large text lay out properly.** Segmented controls
  stack instead of squeezing options to "…", notices keep their buttons side
  by side, and popovers no longer cut their content short on the right.
- **Terminals keep their size.** They no longer lose their right edge at
  fractional display scales, hidden terminals keep their size when you
  change displays, and a popped-out terminal resizes with its window.
- **A terminal on another desktop is no longer blank after a color change.**
- **A terminal can't be frozen by an image path a program prints.**
- **Chief setup on a new profile opens when and where it should,** and keeps
  the keyboard on the agent you pick.
- **App shortcuts wait while the palette or another overlay is open.**
- **Fields save when you leave them,** in Settings, the crew charter and the
  delegation table.
- **Undo in the notebook editor puts the cursor back where it was,** instead
  of selecting the restored text.
- **Clearing a note in an answer no longer swallows what you type next.**
- **"+ Overall note" in the review notes saves your note.**
- **Pressing `s` in a review again starts another setup agent** when the
  first one didn't get navigation working.
- **You can annotate text in list items, quotes, alerts, footnotes and
  `<details>` summaries.**
- **Screenshots and tables in lists and quotes are no longer squeezed.**
- **A link to a note deleted or renamed on disk is marked missing.**
- **A Notebook row says "in sync" only when it is.**
- **Move to desktop… moves the tile of the row you used.**
- **Open follow-ups under a completed plot stay in view in the Garden.**
- **Garden search finds an automation seed by its exact id, and open seeds
  never drop out of a garden with more than 1,000 seeds.**
- **A check report can't overwrite another agent's file on a seed.**
- **`attn terminal --timeout` covers the whole call again.**
- **An outpost that can't reach its home says the command didn't run.**
- **`--json` works for `attn vent`, `attn vent withdraw` and `attn
  presence`.**
- **Delegates whose names contain spaces keep their whole name in the
  delegation chain.**
- **An unavailable "Resume on …" button can be reached with the keyboard,**
  so you can read why it is unavailable.
- **Seed note excerpts no longer show a stray space after bold text.**

### Removed
- **The attention (PRs) drawer.** Home lists your pull requests with every
  action the drawer had. ⌘⇧P is now unassigned.
- **`attn refine`.** Attn Lens now refines dictation through `attn model
  call`. A `dictation.refinement_agent` you had set carries over to
  `model_calls.agent`.
- **The CLI's release-mismatch warning.** The CLI warns only when its
  protocol differs from the daemon's, and that warning also appears beside
  any command the daemon refuses.
- **Garden Review and Garden Advisor.** No one used them, and Garden v2
  replaces them.

<!-- changelog-commits: 8bf9587f6a0c01e2dd96cf840a36866775064cf9..639d8c06c18276edfce9bd712bd394f628f49a25 -->

---

## [2026-11-17]

### Added
- **You can pick a color scheme.** Settings → General lists color schemes
  under Theme, each with a few swatches. attn ships its own scheme plus
  Catppuccin (Mocha or Frappé in dark, Latte in light). The choice applies
  live to the app and its terminals. `attn settings set color_scheme <id>`
  does the same from the CLI, and `color_overrides` changes single colors.
  While overrides are set, Settings shows "Custom colors" with a Reset.
  `attn guide colors` has the names and examples.
- **The snooze menu offers "Standby until…".** Picking a time asks the
  session's agent to put the seed it tends on standby until then, so the
  agent closes and comes back when the time arrives.
- **Paired senders can refine dictated text and name outposts.** A program
  paired with `attn send pair` can pipe its token and a raw transcript to
  `attn refine --token-stdin` and get back the same refinement the app's
  dictation uses. Killing the command stops the refinement. `attn send
  sessions --json` now gives each outpost session a `host_label` with the
  outpost's name, beside the `host` id.
- **You can write your own harness plugin.** The plugin SDK
  (`@victorarias/attn-plugin`) adds `client.driver`: one registration that
  covers launch, resume, models, input, compaction and recovery. It ships
  with an installable sample harness and a guide page, "Writing harness
  plugins". A driver can declare its display name, and a worktree plugin
  can say how long attn waits for each surface it handles.
- **A native app can be built from source as a preview.** `make install
  INSTANCE=<name> APP=native` installs a new Rust app in place of the
  current one on a named instance. It is being built to match today's app
  and uses less CPU and memory. Releases still ship the current app.

### Changed
- **attn has a new logo.** The app icon, the website and the README now show
  a black cat with neon circuit lines in its ears.
- **`attn seed standby` closes the session by default.** Standby now closes
  the session, compacting first when it can, unless `--stay` keeps it open.
  `--in` and `--at` also set the seed's reminder to that time, with the note
  as its message. `--close` and `--compact` are gone.
- **An agent can't harvest a seed while its ask to you is still open.**
  Harvesting used to delete the seed's open asks, so a question could vanish
  before you saw it. The harvest is now refused, naming each open ask, until
  you answer or the agent withdraws it. Your own harvest and any wither
  still withdraw the asks, and the reply names them.
- **Nisse is now Sigma, and runs as a plugin.** The harness is no longer
  built in: install the `sigma` harness plugin to use it. The earlier
  Pi-based Sigma experiment is removed.
- **Closes that attn made read "attn", not "you".** The ledger now records
  attn as the closer for a session closed by `/clear` or `/resume`, a crew
  member's day ending, or an outpost being removed.
- **Automations can reach repositories on ssh-only hosts.** When you have
  your own clone of a repository in your projects directory, automations
  clone and fetch it the way that clone does, instead of always using
  HTTPS. Each repository is cloned once again after the update.
- **attn spends far less of your GitHub API budget.** Only the home polls
  pull requests, so outposts no longer poll them too. An unchanged pull
  request costs nothing to re-read. A watch on a pull request GitHub can no
  longer find ends after ten minutes with one last update, instead of being
  polled forever. The daemon log shows attn's share of each rate-limit
  window.
- **The experimental code review reader is easier to read and faster.**
  - **Stepping:** ← and → keep a step's heading and prose in view.
  - **Colors:** an opened file keeps its syntax colors.
  - **Docked tile:** the key line and long code lines wrap to fit.
  - **Brief:** it opens with the title and the change's facts. Its diagram
    can be walked arrow by arrow, with Before and After.
  - **Map:** the step's story sits beside the diagram, with captions and
    grouped blocks written in plain mermaid.
  - **Language server:** a question shows what it is waiting for. A late
    answer is offered in the note line instead of interrupting.
  - **Speed:** on a very large repository a review opens in seconds, where
    it took minutes.

### Fixed
- **Shell panes keep the PATH your shell builds, and their history.** attn
  replaced a pane's PATH with one captured when the daemon started, which
  dropped entries such as Nix, direnv, or anything added only in an
  interactive terminal. It also ran bash and sh with a temporary home, and
  zsh with a temporary `ZDOTDIR`, so history went to a folder attn deleted
  when the pane closed. Panes now run your own startup with your real home
  and put attn first on the PATH afterwards.
- **The Quick Capture shortcut no longer crashes the app.** Pressing it
  while the pointer sat on the screen's top edge, such as on the menu bar,
  aborted the Mac app. The panel now opens wherever the pointer is.
- **The Linux daemon uses about 25 MB less memory.** The daemon kept memory
  it had already freed. It now gives that memory back, which brings a
  long-running daemon from about 129 MB to about 104 MB.
- **An open Garden no longer keeps the daemon busy.** With the Garden open,
  every note any agent wrote made the app ask for a new review, and each one
  cost seconds of daemon CPU and thousands of git launches on a large
  garden. The app now asks only when the Garden opens or a seed changes, and
  a review looks only at the seeds it judges.
- **A Codex session no longer sticks on "needs approval" after you
  answer.** When the approval prompt and your answer arrived in the same
  moment, the session stayed in pending approval. It now returns to working.
- **Codex sessions keep their conversation through reloads and standby.**
  Reloading a shared Codex session after a daemon restart could move its
  terminal to a new session. A Codex agent woken from standby by seed mail
  could lose the conversation it had just resumed. Both now stay on their
  session and conversation.
- **Asking an agent to close always closes it.** If the Claude mod went
  silent just as the agent's turn ended, the close waited forever. It now
  closes, and says the compact did not run.
- **A shell on an outpost survives an outpost restart right after it
  starts.** An outpost daemon that restarted moments after a terminal was
  started there could remove that live terminal and end your shell.
- **Updating two outposts at once works.** Two outposts on the same
  platform each built the update and overwrote each other's result, so one
  failed with a missing file. They now share one build. The update banner
  names outposts at the same step together: "sandbox and oma: Copying it
  over."
- **Plugins start and recover more reliably.** A plugin still being
  installed no longer starts from its temporary folder when the daemon
  starts at the same moment. After a restart, a harness plugin gets its
  running sessions back before it takes new input, and inbox messages wait
  through an uncertain delivery instead of being dropped.

### Removed
- **The "Collapse utility terminal" shortcut is gone.** The panel it
  belonged to was removed earlier and the shortcut did nothing. It no longer
  appears in the shortcut editor, and its key, ⇧~ on macOS, is free again.

<!-- changelog-commits: 462d90e157e09283c10c98c0305f57c6d1abdbbe..8bf9587f6a0c01e2dd96cf840a36866775064cf9 -->

---

## [2026-11-11]

### Added
- **Experimental: agents can present a change for you to review inside attn.**
  With Code review on (`code_review_enabled`), tell an agent "present the
  change" and it opens a review in a tile beside it. You can read the change
  in the order that explains it, as a brief, a walkthrough or a sequence
  diagram, and open any file whole or search the repository. You can jump to
  definitions and uses, ask questions the agent answers under the line, edit
  lines directly, and send one review with a verdict. All of it works by
  keyboard, and it works on outposts too. If a language has no code
  navigation, one key starts an agent that sets it up. `attn guide
  code-review` covers the keys and setup.
- **Accept all recommended in asks.** An ask with several recommended
  choices now has a button, and the `a` key on the desktop, that selects
  every recommendation at once. Questions with no recommendation stay
  unanswered, so you can review everything before you send. The phone has
  the button too.
- **Seeds mentioned in an ask open with a click.** Seed ids and slugs in an
  ask's subject, questions and text become links that open the seed in the
  Garden. Only mentions of real seeds are linked, and code is left alone.
- **Snooze an agent from the Asks drawer, and its asks snooze with it.**
  When an agent is snoozed, its asks no longer count in the asks badge,
  Home or the sidebar. They wait under "Snoozed" at the end of the drawer
  with the time the snooze ends, and they come back when it ends. The
  drawer's Snooze button and its `s` key open the queue's snooze menu. On a
  snoozed ask they read Wake. The phone gets no push for a snoozed agent's
  ask, and it gets one when the snooze ends.
- **The pane header shows the session's short id.** These are the same 8
  characters agents use to name sessions, and clicking them copies the full
  id. They hide first when the pane is narrow, so the title is never
  crowded.
- **Markdown files on outposts open in tiles.** `attn open` and files sent
  by an agent on an outpost now open that outpost's file, kept up to date
  as it changes. Annotations work on these tiles, and recent files (⌘P)
  list them with the outpost's name. If the outpost goes unreachable, the
  tile says so instead of showing old content as if it were current. It
  updates again once the outpost reconnects. A link that cannot open shows
  why.
- **`attn` commands work inside a Codex `/side` conversation.** They act as
  the session the terminal shows, instead of failing with "is not showing a
  session".
- **`attn daemon stop --terminals` ends an instance's terminals too.** A
  plain stop still leaves terminals running so they come back with the
  daemon, and it now tells you which processes keep running.
- **Session cost knows Claude Fable 5.2.** Before, a Fable 5.2 session
  showed no price at all. It is now billed at $8 input and $40 output per
  million tokens, with cache reads at $0.20.
- **The Chief's onboarding teaches Quick Capture, asks and shortcut
  rebinding.** The tour has you send the Chief a Quick Capture and answer a
  real ask from the asks drawer. It also shows how to rebind any shortcut
  and links a new queue flow video. It uses your own Quick Capture shortcut
  and skips anything you have turned off.
- **A queue flow video on attn.codes.** attn.codes/queue-flow/ has a short
  narrated video of queue flow, and the queue guide links to it.

### Changed
- **Every Claude session loads attn's Claude Code mod.** Messages reach
  Claude without being typed into the terminal, and standby and compacting
  closes work without turning anything on. A Claude session already running
  when you upgrade is still typed into until you reload it. If a Claude Code
  update breaks the mod, attn names the version in the daemon log and in
  the blocked wake.
- **Every new Codex session runs on the profile's shared app-server.** A
  Codex session already running when you upgrade stays as it is until it
  closes. Resuming a closed conversation now works from every path, and
  `/resume` is one of them. Codex automations can no longer name their own
  executable, so set `codex_executable` instead. The upgrade clears it from
  saved automations, and automations no longer write trust entries into
  Codex's config.toml.
- **Quick Capture and tile windows are always on.** They are no longer
  experimental.
- **Crew members start and close instead of waking and sleeping.** `attn
  crew start` and `attn crew close` replace `wake` and `sleep`, and the old
  verbs name the new command. The app's crew controls now read Start, Close,
  In session and Between sessions, and the snooze commands read Unsnooze.
  Four settings were renamed, and stored values carry over:
  - `crew.autosleep_enabled` is now `crew.away_close_enabled`
  - `crew.wake_limit` is now `crew.mail_start_limit`
  - `crew.wake_limit_window_seconds` is now `crew.mail_start_window_seconds`
  - `garden.tender_wake` is now `garden.tender_resume`

  The phone app needs this release's update. An older phone is refused with
  a message asking you to update it.
- **Closing a tile returns focus to the tile you used last.** Closing used
  to pick the next tile by position. It now focuses the most recently used
  tile still on the desktop. Closing a document an agent opened follows the
  same rule.
- **Delegated agents act on what a seed's authorization allows.** A step
  the authorization grants, such as landing on main, is now taken without
  asking again. Before, an agent often stopped short where the project's own
  guidance stopped. Dispatching agents also write authorizations as
  instructions the delegate can act on.

### Fixed
- **Claude fast mode is priced at fast-mode rates.** Claude sessions using
  `/fast` showed about half of what fast mode costs. Fast responses are now
  priced at $16 / $80 per million input and output tokens on Fable 5.2,
  $8 / $40 on Opus 5.5, $10 / $50 on Opus 5 and Opus 4.8, and $30 / $150 on
  Opus 4.6. Cache reads and writes scale the same way.
- **Claude Sonnet 5.5 cache reads cost $0.10 per million tokens.** They
  were billed at $0.20, so long Sonnet 5.5 sessions showed up to nearly
  double their cost.
- **Closed browser tiles free their memory.** Each closed browser tile used
  to keep a web process alive until the app quit. Ten open-and-close cycles
  grew memory from about 120 MB to 330 MB, and it now stays flat.
- **Shortcuts work in popped-out tile windows.** Ctrl+Return, Escape and the
  other app shortcuts now act in the window you press them in. Rebinding the
  pop-out key also clears its old key from the menu.
- **The asks drawer stays readable under a long ask.** The note box no
  longer shrinks to a sliver. Choice text is no longer tiny next to the
  questions.
- **Background task failures notify once and clear when the task
  recovers.** A task that kept failing used to pile up one notification per
  attempt. Now you get one per task and subject, and it is marked read once
  the task later succeeds.
- **A waiting agent stays waiting across a restart.** After a daemon
  restart, an agent that was waiting for you could show as working and
  start a new turn. A restarted watcher could also replay an old interrupt
  that closed an open question and held back a message for the agent.
- **A failed automation says why its relaunch failed.** A Codex automation
  that could not relaunch sometimes reported "codex exited with code 1"
  for a Codex that never started.
- **Reloading an outpost agent no longer moves it to the wrong
  conversation.** A `/clear` pending during a reload could commit a stale
  conversation and lose your next prompt. Input refused on any route now
  shows in the app instead of only in the daemon log.
- **Terminals on a freshly restarted outpost open.** A terminal opened
  right after its outpost restarted used to fail with "session not found",
  and keystrokes sent then were lost. It now opens a moment later.
- **Files an outpost agent sends are never lost.** A file sent right after
  a reconnect now opens its tile. Files sent while an outpost was away reach
  your recent files, even if the outpost restarted in the meantime.
- **The outpost update row skips only its own outpost.** In Settings, the
  skip action on one outpost's row used to skip every failed outpost.
- **A crashed terminal host takes its Codex app-server with it.** When the
  host process died abruptly, a busy shared Codex app-server could keep
  running in the background forever.
- **`attn daemon ensure` no longer reports a healthy daemon as
  unresponsive.** It gave a daemon only one second to answer, so on a busy
  machine it failed while the daemon was fine. Now only 15 seconds of
  silence fails it.
- **Updates no longer hang on a stalled fetch or install.** An update run
  stuck in `git fetch` or the install step used to stay open until the
  daemon restarted. Each step now fails after `ATTN_UPDATE_STEP_TIMEOUT`
  (5 minutes by default), and the error names the limit.
- **New tiles fade in smoothly on a busy machine.** Under load, a tile
  opening on a desktop could pop in at full opacity instead of fading in.

### Removed
- **The switches for features that are now always on.** The
  `claude_mod_enabled`, `codex_shared_enabled`, `quick_capture_enabled` and
  `tile_popout_enabled` settings are gone, along with their rows in
  Settings → Experimental.

<!-- changelog-commits: a25889600325b677d7dcc27c9e916a13dbb76aa5..462d90e157e09283c10c98c0305f57c6d1abdbbe -->

---

## [2026-11-09]

### Added
- **Add an outpost by the name you use with `ssh`.** Type `ai-sandbox` in
  Settings → Outposts and attn installs the home's build and shared terminal
  host there, starts it, pairs and syncs the Notebook. There is no binary to
  copy, systemd unit, key file or port to set up. Your own ssh config applies,
  including keys held only in your SSH agent. Remove stops what Add started and
  leaves the outpost's binary, data and Notebook folder in place.
- **Connect in a terminal answers what ssh asks.** When ssh refuses an outpost
  over a host key or authentication, its row shows ssh's message and offers this
  action. Answer the prompt in the terminal tile, including a passphrase, 2FA or
  security-key touch, and the outpost connects with no other step. Resume on an
  exited connection tile runs ssh again in the same tile and pauses background
  attempts while you answer.
- **Run Claude and Codex agents on your outposts.** Their turns, conversations,
  cost and pull request links show on the Mac, messages queue while an outpost
  is unreachable, and the queue skips its offline agents. Delegations and new
  terminals default to the machine that asked for them; pass `--host home` or
  an outpost name to choose another.
- **Open shells on outposts that survive connection loss.** Typing and screen
  updates go through the home, and shells outlast bridge loss, daemon restarts,
  crashes and updates. Remote tiles name their outpost, splits stay on the same
  outpost, and removing an outpost asks before closing its terminals.
- **Resume closed outpost work on the machine it ran on.** The Sessions ledger
  shows each session's host and resumes it there, with its conversation and
  cost continuing. In the Garden, on seed pages and in `attn seed show`, Resume
  names the outpost, and it dims with the reason while the outpost is
  unreachable. If the folder or conversation is gone, Resume says so and leaves
  the seed as it was.
- **Update outposts to the home's build from the app.** A banner or the
  outpost's Settings row uses the same install as Add and keeps shells running.
  Both show "Connecting" the moment you click, repeat requests join the running
  update, and a refusal appears in the banner. A successful update says so in
  one line and closes after 5 seconds unless you hover. Other messages stay
  until they are resolved.
- **The Notebook syncs between your home and your outposts.** Changes flow both
  ways for every Notebook folder your profiles use, outpost rows show sync
  health and conflicts, and seed file transfers use the machine that asked for
  them. If one folder ends up nested inside another, only the inner one stops
  syncing and the Outposts row says why. Files deleted at the home stay deleted,
  even if an outpost was offline while their folder left sync and came back.
- **Outpost shells can use Garden commands and your home settings.** Garden and
  document commands run through the home, with named errors when it cannot be
  reached. Outposts read home settings locally, forward changes to them, and
  keep machine settings separate; leaving enrollment restores the earlier
  settings.
- **The new-session launcher starts agents on the machine you pick.** With an
  outpost attached, recents from every machine appear with a badge showing the
  machine's name and state. Enter, the Tab where list, ⌘Enter and ⌘⌫ act on the
  highlighted row's machine, and the harness strip marks any harness that
  machine lacks. `ai-sandbox:~/projects/` browses that machine's folders,
  `ai-sandbox:attn` searches its recents, Tab completes a machine name, and ⌘T
  with an address opens a shell there. A line under the input says when an
  outpost is being asked, a folder is missing or a machine is unreachable.
  Starting on an unreachable machine is refused right away, and a start on a
  stalled machine shows how long it has waited.
- **An iPhone app shows every waiting agent in one queue.** Install attn from
  TestFlight and scan a home profile's QR code, and the phone connects through
  Attn Cloud. Sessions from every pairing merge into one live list, with waiting
  and needs-approval agents first, longest wait at the top, and each row naming
  its computer and profile. A home that is offline says so and can be forgotten
  right from the queue, and a home that ends the pairing shows its reason.
- **Pair a phone with attn (experimental).** Turn on phone access in Settings →
  Experimental, then open Settings → Phones to show a one-time QR code for a
  profile. A paired phone sees only that profile's sessions, and only a phone
  holding the code can reach your home while pairing is open. A code ends when
  you cancel, leave the page, show a new one, quit the app or when it expires.
  The page shows the link to Attn Cloud with any error, and each phone with when
  it was last seen and a Revoke button. With the setting off, attn makes no
  connection to Attn Cloud.
- **Crew members stay at the top of the phone app.** A Crew section sits above
  Asks, with the Chief first, and a member keeps its row whatever its state. A
  tap wakes an asleep member. If the home refuses, the row shows the reason and
  can be tapped again. An older home sends no crew details, so its sessions
  appear as they did before.
- **Read and answer agents' asks on the phone.** An ask reads as it does on the
  desktop, with its images and mermaid diagrams. Single-choice asks answer in
  one tap, and you can always write your own answer. Images and diagrams open
  full screen with pinch zoom, and an image that can't load says why in its
  place.
- **Open a session's terminal on the phone and answer the agent.** Tap a live
  session to see its terminal, reply from a composer with autocorrect, or use a
  one-row keys bar for Esc, arrows, Enter, 1–3, Tab, ^C and Shift-Tab. Tapping
  the terminal closes the keyboard, and swiping down reads back through earlier
  output. While you use it, the phone sets the terminal's size and the desktop
  shows it scaled; clicking the desktop pane takes the size back. Drafts survive
  navigation, and terminals reconnect on their own when the home comes back.
- **Your phone tells you when an agent needs you, without Attn Cloud reading
  it.** A turn you owe, an approval or a new ask arrives as a notification
  showing the agent, its state and its question. Your home encrypts it and only
  the phone can decrypt it, and tapping it opens that session or ask. A failed
  run shows "run failed". Stops that attn's own notifications started stay
  quiet, in any flow. A push waits up to two minutes for a dropped Cloud Relay
  link to return.
- **The Garden is on the phone.** A Garden tab lists every home's plots and
  seeds. You can read a seed's body, checks and log, add a note, and park,
  harvest, wither or replant with a reason. An open seed updates when its notes
  or body change, and homes the phone can't reach are named, with their
  last-known seeds greyed.
- **`attn send` delivers files and a message to any agent session from outside
  attn.** It works for local and outpost sessions: a program pairs once with
  `attn send pair`, you check a 4-digit code and click Allow in the app, and it
  can then send to that profile's agents. `attn send sessions` lists them with
  the one you last focused, and Settings → Paired senders shows each sender's
  last use and lets you remove it.
- **attn can update itself (experimental).** Turn on Settings → Experimental →
  Self-update to see how attn was installed and what update is available, in
  Settings or with `attn update status`. Start an update from Settings or Cmd+K
  and follow it in a progress banner. If the new build does not start, attn
  rolls back. Agents can ask with `attn update request`, which shows you their
  reason with Update and Decline, but only you can start a run. Reachable
  outposts get the new build before the home restarts and are offline for about
  a restart, and **Update without it** skips one that is holding things up.
- **Automation schedules have a Composer.** Build a schedule with controls and a
  time zone field instead of writing cron, and see the next runs or any error as
  you type. A cron the controls cannot express stays on the Cron tab and saves
  unchanged, and descriptors such as `@daily` now save.
- **Scheduled automations can wake only when something changed.** Give a
  schedule a guard command with "Only run if" in the automation form or under
  `trigger.guard`. It runs in the automation's folder before each run, and the
  agent starts only when the command prints something new. The drawer,
  `attn automation show` and `list` show the latest check, and a failed check
  gets the Failed badge.
- **Every automation can be started by hand.** Run now and `attn automation run`
  work on scheduled and PR-review automations. A run started this way skips the
  guard, gets its own session and leaves the schedule's state alone, so testing
  cannot change what the trigger does next. An automation that works on a pull
  request asks for its URL.
- **Every profile has its Chief as a crew member.** The Chief appears from the
  first start with a slot at the top of the Crew section. A setup popover lets
  you pick its harness, model, effort and Notebook folder from the keyboard, and
  it can sleep and be renamed. If you had a session marked Chief of Staff, the
  new Chief is prefilled from it when you upgrade, and saved asks, mail and pull
  request watches move to the new Chief and reach it once. An upgraded Claude
  Chief with no recorded model keeps the harness default, and `attn crew set
  --model default` gives any member the same.
- **The Chief's first day shows you around.** New users get a full onboarding
  and existing users a short tour, both by conversation and in plain words. It
  covers the Chief's name and charter, delegation roles and suggested models,
  the Notebook, Settings, the shortcuts and an optional analytics offer, where
  vents and tool vents are separate choices. `attn onboarding` shows, finishes
  or restarts it for each profile.
- **Crew members get up to speed from their letters, seeds and current work.**
  They keep their way of working in their charters and always launch with
  harness memory off. Letters keep their session's transcript, and you can
  forget one after confirming; agents consent with `attn conversation forget
  --unlink-crew-letters`.
- **Create, retire and restore crew members.** `attn crew create` adds a member
  with no daemon restart. `attn crew retire` releases its seeds, puts it to
  sleep and refuses new mail, while keeping its home, name and unread mail.
  `attn crew restore` brings it back.
- **Crew members can be renamed, and names belong to a profile.** Use `attn crew
  rename` or Rename in Manage crew, even while the member is awake. The name and
  session label change at once, and the home folder takes the new name at the
  member's next wake. A member's mail and history stay with it, two profiles can
  use the same name, and the session list shows a member as one row.
- **Crew homes can live in the Notebook.** Members created with `attn crew
  create` get a home at `crew/<name>/` in their profile's Notebook. `attn crew
  move-home` brings a home from anywhere into the profile's current Notebook,
  and `attn crew set <member> --home <folder>` points a member at a folder that
  was moved or renamed. Closed sessions follow the home, subfolders included,
  so they stay resumable. A session on an outpost keeps its own folder, even at
  the same path. Changing the Notebook folder moves no homes on its own.
- **`attn delegate roles install` adds attn's roles from the command line.** It
  does what Add Attn roles in Settings › Delegation does: it adds the maintained
  roles your table lacks, keeps your custom ones, turns on roles and the
  attn-workflow skill, and installs the skill for every available harness. The
  Chief uses it during onboarding.
- **attn now has a user guide.** `attn guide` lists tutorials and reference pages
  for the queue, sessions, the launcher, desktops, delegation, crew, automations,
  Quick Capture, agent callouts and more, and `attn guide <topic>` prints one in
  the terminal. The same pages are in the repository under `docs/guide`.
- **Tell an agent to "wrap up" and it closes itself.** The agent briefs its
  delegates, cleans up its own work and raises anything that needs you with one
  question. When nothing is left, it closes with `attn agent close --self`, a
  command now listed in the help agents search.
- **Agents can compact their conversation and then close.** `attn agent close
  --self --compact` and `attn seed standby --close --compact` compact as soon as
  the asking turn ends, even with a shell or monitor still running, and close
  the session. They work for shared Codex and for Claude sessions with the
  Claude mod, on outposts too.
- **A seed can go on standby and wake its tender when mail arrives.** `attn seed
  standby <seed> -m "<note>"` leaves a note on what to do next. When seed mail
  arrives and the tender's session is closed, attn reopens that session and
  hands it the mail and the note. The Garden marks these seeds on cards and list
  rows, along with the pull requests they wait on, and adds an `is:standby` lens.
  `attn seed ls --standby` lists them. Temporary failures retry on their own,
  and a wake that can't be fixed raises a critical notification that opens the
  seed.
- **Set a reminder on a seed.** `attn seed remind <seed> --in 20m -m "…"` (or
  `--at <time>`) posts the message to the seed's mailbox at that time, so
  whoever tends the seed then reads it in their inbox. `--clear` removes it, and
  harvest or wither clears it. A seed holds one reminder, a new one replaces it,
  and reminders persist across daemon restarts. `attn seed show` and `attn seed
  ls` show an armed reminder.
- **A seed can watch a pull request.** `attn pr watch`, `unwatch`, `ls` and
  `status` take `--seed`. Updates reach whoever tends the seed when they arrive,
  a handover moves the watch along, and harvesting or withering the seed stops
  it. Each seed's watch reports its own readiness, so a formal review and a
  green-checks watch on one pull request no longer overwrite each other.
- **Agents can read only what changed on a seed.** `attn seed show` and `attn
  seed notes` end with a bookmark, and `--since <bookmark>` returns just the
  entries saved after it, across a plot's whole tree. Seed bells name that exact
  command, so a watching agent reads what changed instead of the whole seed.
  `notes --kind` keeps one kind of entry, a child sees its parent's outline, and
  `show --section <heading|id>` prints one part of a body.
- **Seeds can carry checks.** A check is a numbered statement the seed must
  prove. Add them with `attn seed plant --check`, in a plot's JSON or with `attn
  seed check add -m`; attn picks the next free id if you leave it out and refuses
  a taken one with its owner. Agents define, report and judge them as part of
  their work, and a delegated agent's opening names the seed's checks, including
  inherited shared ones. The Garden and seed tiles let you confirm, reject,
  uncheck or reopen each one and open its evidence. Checks never block a move.
- **Reporting a check is one call.** `attn seed check report -m` reads like a
  commit message: a summary line of up to 400 characters, then any detail.
  `--evidence` also takes local files, and a report with several problems is
  refused once with all of them listed.
- **Seed edits save numbered versions you can roll back.** An edit made from a
  stale export is refused, empty bodies are refused, and `--note` records what
  changed.
- **Planting a seed shows similar open seeds.** You can spot a duplicate right
  away, and planting still succeeds if the lookup fails.
- **Give a seed's agent your words on what it may do.** `attn delegate
  --authorization` saves what the agent may do without asking and where it
  stops, and every delegation or handover opening repeats those words. Change or
  clear them with `attn seed authorization` or on the seed's page, which shows
  who set them and when. A change is typed into the agent working on the seed as
  a user message, and the page shows whether it has arrived yet.
- **Seed cards in terminals can take you to the agent.** Hovering a seed id in a
  terminal offers a "Go to <agent>" button. It brings up the seed's live tender,
  or the last session that tended it if that session is still open, including
  agents on outposts. The button is left out when neither session is open or
  when that session owns the terminal you are in.
- **Experimental: attn can reach Claude without typing into its terminal.** With
  the `claude_mod_enabled` setting on, a mod that attn ships hands each message
  straight to Claude, on the home and on outposts, so it no longer races your
  keystrokes. An idle session starts a turn, and a working session reads the
  message in its running turn, even while a permission question is open. After
  you press Esc, attn's own messages wait until your next prompt and are listed
  above the prompt, while your own words are submitted. A ring the mod gives back
  shows as waiting and is unread at home again, even if the link drops or the
  daemon restarts. attn falls back to typing whenever the mod is not connected.
  The guide page "Using the Claude mod" has the details.
- **Tiles can pop out into their own windows on macOS.** The tile header's
  button, Cmd+Shift+O or the palette moves a tile into a separate window, and its
  terminal, browser page or editor keeps running. Closing the window, Cmd+Shift+O
  or the palette brings it back. Popped tiles reopen where you left them after a
  restart.
- **Hovering a shelf chip gives you a peek at that tile.** A panel shows the
  terminal's latest text and a reply box, without moving anything on screen. Each
  tile's mark on a stacked chip is its own hover target. A reply stays until the
  terminal confirms it, and if it can't be delivered you keep the text, see why,
  and can copy or resend it.
- **Resize the sidebar.** Drag the handle on the open sidebar's right edge, even
  when a browser tile sits beside it. Esc cancels and a double-click returns to
  the default width. ⌘⌥] and ⌘⌥[ (Ctrl+Alt+] and [ on Linux) and the palette's
  "Widen the sidebar" and "Narrow the sidebar" step it by 40px, "Reset sidebar
  width" clears it, and Settings → Appearance has a width row. A step or value
  past a limit names that limit and saves nothing.
- **Usage analytics can keep a local record of how you use attn.** A switch in
  Settings › Experimental, off by default, records daemon events, the shortcuts
  and commands you use, and samples every 20 minutes of memory per kind of attn
  process and counts of what is open. Each `attn` command gets one entry, named
  as you type it, with its exit code and any refusal reason, and hooks appear
  under their own names. Records say which setting changed, why a git operation
  failed, why a session ended and the signal that ended its terminal, how the
  daemon's previous run ended, the build that wrote them, and the model asked
  for and the one the agent reported. Text is reduced to its length, subjects and
  ids are hashed per install, and repository names and paths are never recorded.
  Each outpost records its own usage and sends it to the home, naming the outpost
  as a hash.
- **Settings › System › Analytics shows that record and can share it.** You can
  browse every stored row, see how much is kept and clear it. Sharing with attn's
  maintainers is off by default and nothing is sent unless you turn it on. When
  on, the home uploads every 5 minutes and shows when it last sent, what waits,
  any refusal and outposts it can't reach. Only the production instance uploads
  by default; other instances upload nowhere unless `ATTN_ANALYTICS_INGEST_URL`
  names a service, and the page says where uploads go. Forget this install
  deletes the server copy and starts a new install id. Records an outpost held
  offline don't outlive turning analytics off, clearing or forgetting.
- **Analytics shows what each agent run cost.** Settings › Analytics has a run
  view with one record per stretch of agent work: what started it (you, a ring, a
  crew heartbeat, an annotation, a launch prompt or the agent itself), how long
  it ran, how it ended, its approvals, its tokens and price, whether the agent
  asked for your turn and when you first typed. A run is recorded only if
  analytics was on for all of it.
- **Analytics can show whether quiet stops hide something you needed to read.**
  With analytics on, attn checks when an agent woken by a notification stops on
  something the queue isn't already showing, or when the agent asked for your
  turn. It asks the small model that judges session states, once per stop, at
  about $0.0012 per call, and stores only the answer. This never opens a turn.
- **Agents can report what got in their way with `attn vent`.** With Usage
  analytics on, agents say whether a vent is about attn or their other tools
  using `--about attn|tools`. Only attn vents can be sent to attn's maintainers,
  and tool vents are offered only when you turn them on. From the Analytics page
  you can open a vent's session or transcript, plant a seed from it, dismiss it,
  refile it under the other kind with `s`, and undo.
- **attn offers new Codex versions and moves shared Codex onto them.** With Shared
  Codex on, a banner and a notification offer Install, which runs Codex's update
  in a terminal tile. Once no conversation is running a turn, attn restarts the
  app-server on the new Codex and terminals reconnect with what you typed still
  in place; if the new Codex refuses to start, the old one keeps running. The
  banner names what a restart waits on and offers Restart now, Retry and reloading
  tiles on an older Codex. Until the restart, new terminals match the running
  app-server while that version is still installed. `attn codex status`, `update`
  and `restart` do the same from the CLI. Banners also take their own row instead
  of covering the top of attn.
- **attn warns when one conversation is open in two terminals.** Resuming a Claude
  conversation that another terminal still runs used to leave two processes
  writing to it with nothing on screen. Both tiles now warn until only one has it
  open, including when the other session is on another machine.
- **Nisse is available as an experimental harness.** Turn it on in Settings ›
  Experimental and attn runs the Nisse server, opens sessions in its TUI, follows
  their state, delivers messages as follow-ups and lists its models in the
  pickers. Sessions start with attn's instructions, and their `attn` commands act
  as that session.
- **The asks drawer shows what you replied to.** Press `r` or click Replied to see
  the last day's answered asks, with the answers and note you sent.
- **Agents can build a skill that drives your product.** The attn-workflow skill
  has a feature map process: agents ask which features your product has, then
  write a `drive-<app>` skill that starts it on an isolated instance and maps
  every way into each feature for people and for agents.
- **`attn presence` can print just the ids scripts need.** `--session-id` prints
  the current session and `--seed-ids` prints every seed it works on, which suits
  git hooks.
- **`attn agent peek` labels a Claude suggestion.** A suggestion in Claude's
  composer looks like typed text in peek's output, so agents could report it as a
  lost draft. Peek now says when the text is Claude's suggestion, in both its text
  and `--json` output.
- **Settings → Attention queue has a "Put the crew in the queue" switch.**
  Searching Settings for "crew" finds it. It is the same setting as the command
  palette's "Put the crew in the queue".

### Changed
- **Every desktop is now one row of tiles with a shelf.** A desktop shows as many
  columns as fit at a width you choose, and tiles that don't fit wait as chips on
  a shelf. Desktops you already have open as a row with every tile and session
  intact. ⌘⌥←/→ slide along the row, ⌘⌥⇧←/→ carry a tile, ⌘⌥⇧↑ sends it to the
  shelf, and ⌘⌥− and ⌘⌥= change how many tiles fit. Chips and tiles can be
  dragged, and layout changes animate on a spring. The narrowest tile width is in
  Settings → Appearance. A browser tile on the shelf keeps its page, and agents
  can still control it.
- **The window's title bar is one toolbar.** New, Commands, the flow switch, the
  sidebar toggle and Notifications sit beside the window controls, the shelf or
  queue bar takes the middle, and every other button and the profile selector sit
  on the right. Tiles and the sidebar list gain height. Linux shows the same band
  under its native title bar.
- **Only the shelf rearranges your tiles.** Cmd+J, queue steps, the sidebar and
  the palette slide the row to the tile and leave its order alone. A shelf chip,
  its menu, the dots and peek's Open bring the tile beside the selected one,
  which stays where it is, unless the two cannot share the screen; then they jump
  too.
- **A tile dropped beside a shelf chip comes on screen next to that chip's tile.**
  The dropped tile becomes active, so every drop has a visible result. If a saved
  width keeps the two apart, attn clears only as much as it needs to. If two tiles
  cannot fit side by side at all, the dropped tile shows alone and a message says
  what would make room.
- **An agent opening a document or tile off screen gets your attention.** The tile
  slides into view if the active tile can stay. Otherwise its chip waits and ⌘J
  takes you there. Focus never moves.
- **More tiles (⌘⌥=) makes room when a dragged width is in the way.** It clears
  the widths in the way and says so. A width dragged on a big display gives way on
  a smaller screen and returns when the room does. The shelf's width label shows
  only tile counts your window can reach, with the current count highlighted, and
  the limit message says when a narrower width in Settings → Appearance would fit
  another tile.
- **A maximized tile no longer has a Focus bar above it.** The tile fills the
  desktop, and its own header carries a "Return to row" control. Esc and ⌘⇧↩ still
  return. Review document tabs stay, shown only while one of two or more review
  documents is maximized.
- **Agent tiles have a two-row header that fits any width.** The top row holds the
  state dot, title, settling and ask signals. The second holds the seed, role,
  host, usage and provenance. As a tile narrows, pieces step down in a fixed order,
  so signals never disappear, and the header refits when you change the app's text
  size.
- **Inactive tiles keep their signals lit.** An inactive tile dims its body and
  identity details, while its state dot, ask chip and settling indicator stay at
  full strength.
- **A terminal takes the size of the screen you last used.** When several clients
  show one terminal, the one you last typed in, pointed at or focused decides its
  size. The others draw it whole, scaled to fit and centered, instead of being left
  at the wrong width.
- **The new-session launcher has a more polished look.** The selected row, the
  input and the active harness carry an accent color. Rows have line-icon tiles,
  the harness strip is one track, and a small heading says "New agent" or "New
  terminal". Layout and keys are unchanged.
- **New terminals run in one shared terminal host by default.** New and reloaded
  terminals share one host, which uses less memory, and the app streams output
  only to the terminals it shows. Output arrives once per frame: three streaming
  terminals dropped from about half a core to about a fifth, with no added typing
  delay. Terminals already running keep their process until they reload. Settings
  → Agents and models → Shared terminal host turns it off, and a stored value
  still wins. Outposts follow the home's setting and a machine with no host keeps
  dedicated workers. The released Linux host also runs on Ubuntu 22.04, Debian 12
  and Rocky 9.
- **Agents start directly under their terminal by default.** Nothing you see
  changes, and each agent uses about 9.6 to 9.7 MB less memory, measured on a Mac.
  Agents already running keep their launcher until they reload. "Direct agent
  launches" in Settings → Agents and models turns it off.
- **Agents come back on their own after a machine reboots.** attn resumes every
  agent's conversation after a reboot, on the home and on outposts. Each one waits
  at the prompt and owes you a turn, so expect a full queue after a reboot. Shells
  stay stopped until you open them.
- **Asks are on by default.** New agents send you their questions with `attn ask`
  and carry on while you answer from the Asks drawer. Settings → Agents and models
  → Asks turns them off, and a stored value still wins. Agents keep the setting
  they launched with.
- **Ask answers and Quick Captures are typed into the agent's conversation.** They
  arrive as your own message, so auto-mode reviewers in Claude Code and Codex
  accept the approvals in them. They go in at once while the agent works, idles or
  waits, and only a pending approval holds them back. `attn agent inbox` no longer
  returns them, and a crew member woken for one does not spend its wake limit.
- **Answering an ask keeps that agent on screen.** The answer still settles the
  agent's turn, but the queue no longer swaps the view to the next agent behind the
  drawer.
- **Quiet queue notifications are on by default.** In queue flow, an agent woken by
  a notification stays out of the queue unless it needs an approval or runs `attn
  turn open`, which also works in desktop flow. An agent that finished something
  you should read puts itself in your queue. A reply to something you sent through
  Quick Capture or a paired `attn send` still opens a turn. The switch is in
  Settings → Attention queue, along with "Show hidden sessions in the queue", which
  stays on by default.
- **The crew switch also brings the Chief into the queue.** A Chief that is owed a
  turn waits in the queue and keeps its row in the Crew section, and you settle or
  snooze it like any agent. When a delegate reports, the Chief asks you only for
  decisions you alone can make, and opens its turn for a result you should read.
- **Closing the agent on screen in queue flow takes you to the next turn.** It does
  what ⌘J does, past the agent you closed. You stay put if nobody is waiting, or if
  you close another agent from its row, a shell, or one of two tiles showing the
  same agent.
- **A close you asked for always finishes.** A draft, Enter, an annotation or a
  phone prompt no longer cancels it, on the home or an outpost. Anything sent while
  the session closes is refused with a message saying so. Your annotations and the
  words Claude gives back at Esc are submitted whatever the composer holds.
- **Rings reach agents that are really at their prompt.** A parked agent with
  background work no longer holds its unread items for up to 30 minutes, and an
  agent in the unknown state can be rung, which is often what wakes it. Crew
  heartbeats and input the Claude mod returns follow the same rule.
- **Your agents' own pull request comments no longer ring their watch.** Watches
  stay quiet about anything your own account wrote, while everyone else's comments
  still arrive and state changes always ring. "Ring on my own PR comments" in
  Settings → Agents and models turns the old behavior back on, and `attn pr
  wait-ready` still delivers everything.
- **`attn crew apply` puts a member's saved settings into effect.** The command and
  the Apply button in Manage crew reload in place and keep the conversation on the
  same harness; on a new harness the member writes a letter and continues there.
- **Plain `attn handoff` leaves a crew member asleep.** The session ends and the
  member sleeps until something wakes it, even while you are at the machine. The
  `--nap` and `--sleep` flags are gone.
- **`/clear` keeps a crew member's day.** After `/clear` in Claude Code or `/clear`
  and `/new` in Codex, the member stays bound to its terminal, even if the daemon
  crashes partway through. `attn crew prime` re-orients it.
- **A crew member's seeds stay with the member across sessions.** Its claims and
  watches outlive any one session. `attn seed tend <id> --for <name>` replaces
  `--member`. Resume on a member's seed focuses or wakes the member instead of
  reopening an old session, including work assigned from another session.
- **Replying to a crew member reaches the member.** A reply goes to the member's
  current session, or wakes it if the session that wrote has ended.
- **A crew member woken by an update is told what woke it.** An inbox wake lists
  the seed updates and who sent messages, says you did not open the session, and
  asks the member to read its inbox first. A member with a written charter follows
  it. A member without one, one still onboarding, and the Chief greet you after the
  cause.
- **`attn agent reload` accepts an awake crew member's name.** A sleeping member is
  refused by name and stays asleep.
- **Quick Capture lists the Chief once, on ⌘1.**
- **Paused seeds are called parked everywhere.** The CLI, app, search and prompts
  now agree with the board. The search filter `is:dormant` is now `is:parked`, and
  the old word is no longer accepted. Existing seeds are renamed on upgrade and
  keep their age and board position.
- **A seed's first read leads with the news.** `attn seed show` puts the newest
  entries first and the body last. A plot shows its open children as a board, with
  closed ones folded into a count, and `attn seed ls --plot <id>` lists every
  child.
- **A seed's log now records every change.** Moves, links, edits and ask answers
  each write one entry, including the reason or park comment, so a seed's history
  reads complete in the CLI and the app.
- **Dispatchers can close their delegates' seeds without `--force`.** A session
  above a seed's tender in the delegation chain, or the profile's chief, can move
  the seed. The log records who moved it, and the delegate hears about it.
- **Closing a seed twice is no longer an error.** A repeated move exits cleanly and
  keeps any new reason as a note. `harvest --when-merged -m` keeps your reason,
  refusals fit on one line that names the next command, and every move says who it
  rang.
- **A plot closes after its children.** Harvest and wither refuse a seed with open
  children, even with `--force`, and name each open child and the ways out. Closing
  the last open child tells the plot's tender, and an agent tending a plot hears
  updates from the seeds under it.
- **Attaching a file with a name the seed already has replaces it.** This ends the
  `-v2` and `-final` copies. `attn seed show` and the app mark evidence as changed
  since its report when the file no longer matches.
- **Seed slugs work wherever a seed id does.** That covers every `attn seed` verb,
  `delegate --seed` and `ask --seed`; a slug shared by several seeds is refused with
  each match listed. Plot payloads can set `part_of` and `discovered_from`, and
  children use `after` in place of `blocks`.
- **Garden word searches put the best matches first.** Results are ranked by how
  well they match your words.
- **Agents learn what attn offers from one map.** New agents start with how to
  behave plus a single map of attn's capabilities, which you can also read with
  `attn --help` and `attn skill`. Every command listed there answers `--help`. The
  separate `attn` skill is retired: agents already running are pointed at the map,
  and attn removes the skill folder only when every file in it is one attn
  installed.
- **Agents ask how to deliver when nothing says.** The bundled skills cover pull
  requests and trunk delivery. Agents no longer assume pull requests or a main
  branch: they follow the task and the project's guidance, and ask you when neither
  covers delivery. A repository whose guidance declares trunk has agents finish when
  the landing step pushes.
- **Orchestrators close their delegates when the work is done.** Finished Builders
  and Pathfinders used to stay open as idle sessions until you closed them. An
  Orchestrator now closes each one after reviewing its result.
- **Agents get broader engineering guidance.** The attn-workflow skill keeps each
  principle in its own file under an index of when it applies. A costly design
  choice can run as independent prototypes, one per model your Prototyper role
  offers, and you can tell a Pathfinder to dispatch without stopping for your
  review.
- **Editing an automation no longer breaks its thread.** After any change to an
  automation's prompt, agent, model, effort or location, the next run starts a new
  session on the same seed, and the old session keeps running. If the old session
  later takes the seed back, attn respects that once the new session has delivered a
  run on it.
- **Codex automations run only in folders you already trust.** Attn no longer
  watches Codex's screen to answer its trust question. A folder counts when you have
  worked there, in its repository or in another checkout with the same origin, or
  when Codex already trusts it. Any other folder fails the run with the reason
  before Codex starts, and the automations drawer offers a button that opens the
  agent in the repository so you can answer its trust question.
- **The automation editor covers more cases.** Rarer settings such as continuity and
  catch-up live in one Advanced section, with chips for values you changed. Manual
  automations can work in a pull request worktree, Folder has a Browse button, and
  you can read and copy an automation's definition. Automations using other drivers
  open and keep their driver.
- **Delegations and new terminals respond sooner.** `attn delegate` returns as soon
  as a delegation settles instead of up to a quarter second later, and a typical new
  terminal starts about 30 ms faster.
- **Opening a pull request shows its fresh CI status right away.** You no longer
  wait for the next refresh, and a failed fetch says so instead of showing stale
  details. Dashboard updates go out only when GitHub reports a change.
- **`attn terminal move` moves agents and shells between desktops.** Their processes
  keep running. It replaces `attn session move`, and `attn terminal open --desktop`
  now creates a missing numbered desktop.
- **`attn version` says how the binary was built.** It prints the channel, commit
  and whether the tree was dirty, and `attn version --json` gives the same as JSON.
- **`attn state explain` shows what the shared Codex server reports.** Each thread
  status appears as an `app_server` row, so a stuck tile can be compared with the
  server's view.
- **Typing on an outpost echoes about a round trip sooner.** Keys stream in order
  without waiting for the previous key's answer, which matters most on slow or
  relayed links. Keys typed before attn knows an outpost is offline may run when it
  comes back, and those keys don't flash their tile.
- **Typing stays responsive during a Notebook first sync.** The connection to an
  outpost paces large transfers and terminal floods to the network path, so
  keystrokes no longer wait behind them or another shell's flood.
- **A silent outpost gets a full minute before attn gives up.** Short network
  outages pass with nothing refused. The outpost's tiles say "not responding" from 3
  seconds, "unreachable" at 60 seconds, and show when the outpost is still
  connecting.
- **An unreachable outpost no longer costs CPU while it stays down.** Retries back
  off from a few seconds to about two minutes and start over once it connects, and
  it no longer refreshes every session on each redial. Connect in a terminal,
  Re-pair, Update and restarting the home still retry right away.
- **More features follow the home.** Outposts, the narrowest tile width and usage
  analytics apply everywhere when you turn them on in the app. An outpost that had
  its own value uses the home value until it leaves the home.
- **Each profile has one Notebook folder setting.** `notebook.root` is set per
  profile in Settings → Notebook Folder, a blank value uses `~/attn-notebook`, and
  folders you already use carry over. Changing the folder repoints without moving
  files. Settings, Chief setup and `attn settings set notebook.root` refuse a folder
  inside or around another profile's folder or the default folder, and name both
  folders.
- **Settings → Experimental is clearer.** Each feature has a bold name, a
  one-sentence summary and a faint note for its shortcut or when a change starts,
  with an on-off switch. Each group shows how many are on, and search finds every
  feature by name. The palette can turn each one on and off, `attn settings list
  --features` lists them, and `attn settings set <key> ""` returns a true or false
  setting to its default.
- **Experimental flags no longer make settings appear and disappear.** Outposts,
  Phones and Analytics stay in Settings with their switch beside the page title,
  dimmed and marked off until you turn them on.
- **A feature that's off says so the same way everywhere.** Attn names the switch and
  its setting, and where to turn it on.
- **Agent callouts are always on.** Any agent can point you at a part of the app, and
  there is no longer a setting to turn this off. A stored value is removed at upgrade.
- **Quick Capture is always available on macOS.** Ctrl+Option+Cmd+Space opens it from
  any app, and "Customize keyboard shortcuts" rebinds or clears the shortcut. The
  setting is gone. Closing the last visible window now quits attn, so the app no
  longer stays running with no way back.
- **Option shortcuts on macOS follow the physical key.** On keyboards where Option+8
  types a bracket, such as Swedish, ⌘⌥8 and ⌘⌥9 move a tile to desktop 8 or 9 as they
  should. The sidebar width keys are the two keys right of P on every layout, and the
  shortcut editor records and checks keys the same way.
- **attn opens without waiting on your login shell or GitHub.** The app connects first
  and reads your login environment in the background, so a slow shell never holds the
  first screen. Launches wait for the check instead of running without your
  environment. The first screen also stopped waiting for GitHub host discovery and for
  slow reads of attn's own history.
- **A harness being checked shows a small ring on its button.** Nothing moves when the
  ring comes or goes, and a hover says what it means.
- **The `attn` command is now a small native program and starts faster.** Agent hooks
  and most commands run in it directly, and everything else goes to the Go program, now
  named `attnd`, which installs beside it. Commands behave as before. An `attn` found
  without `attnd` names the path it searched, and Linux releases ship both
  `attn-linux-*` and `attnd-linux-*`. A hook takes about 6 ms instead of 14 and about a
  third of the CPU, and tables print in a few writes instead of thousands.
- **Large gardens cost attn far less.** attn sends the app only the seeds that changed,
  so an update drops from about 4 MB to about 11 KB, and adding a note answers in about
  2 ms instead of about 100 ms. Seed text is stored apart from the rest of each seed:
  on about 2,800 seeds the daemon's memory dropped from 145 to 120 MB and each garden
  change takes about 40% less daemon CPU. If you go back to v0.12 or older and return,
  seed text written in the meantime is picked up, and any text it replaces stays as a
  version. Startup no longer reads every seed file's content, which cut startup CPU from
  about 14 s to 9 s on a 2.8 GB Notebook.
- **Listing the Garden is lighter.** `attn seed ls` receives about a tenth of the data
  it did. `attn seed ls --json` and `attn seed ready --json` print only the fields a
  listing shows; use `attn seed show` to read a whole seed. `attn seed ready --all` uses
  about 30% less CPU on about 2,800 seeds, with identical output.
- **Session updates no longer slow down as pull request history grows.** Each update
  reads only the rows that session needs instead of every pull request attn has
  recorded. Usage tracking stays cheap for sessions with hundreds of subagent threads,
  and agents' `attn` commands find their session far faster.
- **attn's app uses much less memory.** Painting no longer creates garbage for every
  cell, and terminal output no longer allocates fresh memory per message: four panes
  streaming text went from about 2 MB/s of growth to under 0.6 MB/s while memory climbs.
  Inactive panes no longer hold a hidden copy of their contents, saving about 12 MB of
  graphics memory per inactive agent pane in a large window. Home is no longer painted
  under the session view, saving about 75 MB on a 2560-wide window, and its lists no
  longer leave about 36 MB behind each time they grow or shrink past a certain height.
  The Garden no longer rebuilds its search text on every session update.
- **attn refuses to run a different build on a session's home.** From inside an attn
  session, `attn daemon`, `attn daemon ensure`, `attn _bridge` and `attn db restore`
  stop if they would replace that session's daemon from another binary. The refusal
  explains how to select an instance instead. `make install` and terminals outside attn
  work as before.
- **attn has a new website.** attn.codes has a new landing page, an About page and a
  "Coming soon" guide placeholder, with the older feature and guide pages unpublished
  for now. Installs now use `brew tap solenesinc/attn
  https://github.com/SolenesInc/attn`, then `brew install --cask solenesinc/attn/attn`.

### Fixed
- **What you type no longer lands in the daemon log.** Every keystroke was logged with
  a preview of its bytes, including passwords typed at sudo or ssh prompts, and the
  volume pushed useful lines out of the log within an hour. Input is now logged only
  when a write fails, and without its contents.
- **Web pages can no longer reach the daemon by rebinding a domain name.** The daemon
  now answers only requests addressed to a localhost name or an IP address. If you set
  `ATTN_WS_BIND` to a LAN hostname and connect by that name, the refusal names the
  host, and connecting by IP still works.
- **attn's plugin runtime no longer trusts a compromised certificate root.** Bun 1.4.4
  drops the emSign ECC Root CA - G3, whose intermediate keys could be used to forge
  certificates.
- **A paused or slow daemon is no longer replaced.** attn used to kill a daemon that
  missed one health reply, which could end its shells. It now replaces a daemon only
  when it proves to be the wrong one, and otherwise reports an error naming the process
  and what to do.
- **Restarting the daemon right after stopping it no longer fails.** attn could report
  a daemon that had already exited as "already running", or refuse to stop because it
  couldn't inspect a process that was on its way out.
- **`attn daemon stop --help` no longer stops the daemon.** `stop` and `ensure` print
  usage for help flags and refuse any other argument by name.
- **An interrupted or quick second backup no longer causes trouble.** A partial file
  could sit under a backup's name and `attn db restore` would pick it and leave the
  daemon unable to start. Backups now get that name only once complete, and cost less
  to write. A second backup in the same second failed with "already exists"; each
  backup now gets its own name and survives rotation in the right order.
- **Terminals come back when the process hosting them dies.** A crash used to leave
  every session stopped and needing a hand reopen. Sessions now revive at their pane's
  size, and a session that cannot come back refuses input.
- **Reloading a session no longer risks losing it.** The replaced terminal worker could
  delete its successor's files as it exited. The reload then failed with "worker
  announced ready but did not answer", or the session vanished at the next daemon
  restart.
- **Opening a terminal after an update no longer fails with "EOF".** With a new build on
  disk and the old daemon still running, a new terminal could interrupt other terminals'
  attach or launch. Terminals now keep running and offer a reload until the daemon
  restarts.
- **A paste into a program that isn't reading no longer freezes your other panes.** Each
  terminal has its own input queue, so typing elsewhere stays instant. A queue past 16
  MiB refuses more input and says so. Sending to an agent that won't take the text within
  5 seconds fails with the reason and keeps your draft. Terminals already running pick
  this up when they reload or move.
- **Closing terminals finishes properly.** Linux shells close promptly, jobs stop across
  process groups even when disowned or ignoring HUP, and a command run right after a
  reload waits for the first shell prompt. An exiting agent also reports its exit before
  it turns idle.
- **A terminal on the shared host reports its exit even if a background job holds it.**
  The job ends with the terminal when the terminal is removed, unless it moved its input
  and output elsewhere, and an exited terminal shows as a defunct process until then. A
  host out of file descriptors no longer spins a CPU core, and a failed terminal upgrade
  no longer ends a session whose output was stuck behind a slow client.
- **An agent on the shared terminal host keeps its state across a daemon restart.** An
  agent waiting for you no longer comes back idle, and one asking for approval no longer
  comes back working. A status the agent reported just before its hook no longer replaces
  the state that hook set.
- **A session no longer stays running forever if its agent exits as the daemon
  restarts.** An agent that exited just as a restarted daemon began watching its terminal
  could be missed.
- **Enabling the shared terminal host on Linux no longer fails at random.** It could stop
  with "text file busy" while starting up. A host that retires early and cleanly is also
  no longer recorded as broken for that build.
- **Waiting Claude sessions keep their place after a daemon restart.** They stay waiting
  and hold their position in the queue.
- **Claude's agent view no longer pulls conversations out of attn.** Pressing ← on an
  empty prompt or using `/bg` moved the conversation into Claude's own daemon, which lost
  the session's label and links, pointed `attn` commands at another terminal and broke
  Reload. attn now launches Claude with that view off. Conversations already in Claude's
  daemon run until you stop them with `claude stop <id>`.
- **Claude compacting by itself no longer sends you to an idle session.** An automatic
  compaction at an idle prompt returns the session to the state it had and opens no turn.
  A compaction during real work, or one you asked for, still ends in a turn. A failed idle
  compact also returns the agent to its previous state right away.
- **Pressing Esc on a Claude session's first turn now settles it.** A fresh session used
  to stay working if its first prompt came more than about two seconds after launch.
- **A Claude Code agent whose woken run fails now reaches you.** If a notification started
  a run that died, such as on a usage limit, the agent sat at its prompt with no turn. It
  now joins your queue and notifies your phone. attn also stops sending heartbeats and
  sleep requests to a crew member whose run failed, until it runs again.
- **Delegated Claude agents no longer stop at the trust question in repositories you
  already use.** A delegation or automation records Claude's trust when a session in that
  profile has worked in the same repository on any machine. In a repository neither known
  nor trusted, a delegation still asks, and an automation fails before it starts. A launch
  stopped at the question reads as waiting for you, and the agent that delegated is told,
  with the screen attached.
- **A capture can no longer land in Claude's folder-trust question after a restart.** A
  Quick Capture could be typed into the open question, answer it with No and still count
  as read. attn restores the question on restart and holds captures until you answer.
- **Nothing gets typed into a resumed or reloaded agent while it starts.** Text sent
  during that window could sit unsent in Claude's composer and count as read. attn waits
  until the agent shows up, and mail waiting for a Resume rings as soon as it does.
- **Waking a sleeping crew member no longer loses your message.** An ask answer, Quick
  Capture or authorization was typed into an agent that had not started yet and marked
  read. It now arrives as a user turn once the agent is up.
- **Mail for an interrupted crew member resumes its conversation.** After a restart,
  queued mail could start a fresh session without the conversation's context and stop the
  original from coming back.
- **A crew member can no longer run as two sessions at once.** A member's earlier session
  now comes back only while the member is asleep, otherwise attn refuses and names the
  session that is awake. Reopening a session right after its handoff no longer lets the
  next wake start a second one.
- **Opening an agent while attn brings it back now attaches.** It used to fail with
  "session not recoverable" just as the daemon revived that same agent.
- **Reloading an agent that hasn't taken its opening prompt keeps that prompt.** The agent
  launched with nothing to do, and a Codex automation run reloaded during startup stayed
  pending forever.
- **A delegation whose agent exits before its first turn reports why.** After a daemon
  restart, attn could launch the agent again and report success, so you never heard about
  the failure.
- **An agent that delegates work now hears from its delegate.** It watches the delegate's
  seed, so it hears when the delegate harvests, withers, parks or sends a ringing note,
  even when it tends no plot above that seed.
- **When your answer asks the agent something, it replies with a new ask.** It used to
  write the reply into its terminal, where you would likely never read it.
- **An agent that exits at once now shows why.** When a login shell's rc file exits
  during launch, its error stays on the exit screen instead of "screen unavailable".
- **A slow or failed read of your login shell no longer costs you its environment until a
  restart.** attn gives the shell 10 seconds instead of 2, shows a notification naming the
  shell, the limit and the error, tries again on the next launch, and clears the
  notification once a read succeeds. An agent found only on your login PATH stays
  selectable in the meantime.
- **Generated titles and waiting states work for more installs.** Agents get them even
  when their harness is only on the login-shell PATH.
- **Background agent tasks stop when they should.** Tasks such as session titles could
  run past their deadline and keep the daemon from stopping when Codex was installed
  through npm. Cancelling now stops the whole task, and a failure from being offline says
  so instead of blaming MCP.
- **Session activity lines stay current with non-English text.** A character cut in half
  made Codex refuse the activity prompt on every retry. Prompts are now always cut between
  characters.
- **Multi-line messages sent to Claude mid-turn show on one row.** Each line break used
  to appear as a garbage character in the transcript. Claude still receives the original
  line breaks.
- **Usage is counted once and not lost.** A reply landing during `/new` or `/clear` could
  go uncounted for good, closing a remote Claude agent could lose its final usage, and
  two transcript readers could add the same Codex reply twice.
- **Automations recover from a session that can't resume.** A singleton whose first launch
  failed or whose session could not resume used to fail every run until someone edited its
  definition. The next run now starts a fresh session and seed, and the failed run stays
  in history. Closing a session that can resume still reopens the same conversation on the
  next run.
- **A Codex automation only counts as delivered once its first turn starts.** The run stays
  pending until the first turn, even across a daemon restart or when the automation is
  turned off, and fails with the saved error if Codex exits. A run relaunched by `attn
  codex restart --now` delivers its prompt or fails with a reason.
- **Singleton automations no longer look like they pile up sessions.** The drawer and `attn
  automation runs` mark only the active session as current. Sessions replaced by an
  earlier definition change stay in the history.
- **Automation runs no longer fail silently.** A first manual run that failed while attn
  was starting up used to report success, and now returns the failure.
- **Saving a scheduled automation from the form works.** Every save used to be refused
  with "schedule.time_zone is required".
- **Started GitHub automation runs finish after a restart.** A review whose agent had
  already started could stay pending forever if its automation was turned off or GitHub
  was signed out. It now completes either way.
- **Shared Codex no longer starts a conversation it cannot save.** A failed write is now
  refused with the error instead of letting an automation be marked delivered on a
  conversation nothing could resume. A slow but healthy write gets up to 60 seconds, a
  quiet restart waits for it, and reloading a terminal during `/new` no longer sends later
  prompts to the wrong conversation. attn's opening note goes in the background, so a slow
  one cannot exit the terminal.
- **Shared Codex survives a stopping or restarting app-server.** A resume could fail with a
  broken pipe, a command could lose a reply from a server that then exited, and a restart
  could close a terminal that was just starting.
- **Shared Codex keeps working after Linux cleans up its socket link.** attn now finds the
  running server without the link, so nothing stops and running turns continue.
- **Shared Codex tiles settle correctly.** A tile could show working for hours while the
  agent sat idle. attn now checks with Codex and settles it, unless a background terminal
  is really running. A slow MCP server keeps the tile working until it is ready, and your
  turn opens then. A Codex session on the shared terminal host also no longer sticks when
  a title arrives early.
- **Shared Codex tiles no longer open on Codex's own update prompt.** Choosing Update now
  there closed the session and archived its conversation.
- **Codex approvals show when Codex actually shows them.** Requests that auto-review
  handles no longer read as needs approval for minutes, and one handed to you appears at
  once. Answering in a shared session you switched to with `/resume` or `/agents` clears
  its approval from the queue.
- **An unused Codex session stays out of its neighbour's conversation.** Quitting one used
  to show the verdict of the newest conversation in the same folder.
- **Codex agents started with a prompt get a title.** The title now arrives after their
  conversation connects.
- **Codex subagents act as their parent's session.** Seed reads also work from their
  profile when no session resolves, sandbox socket errors explain how to run the command,
  and `--profile` refuses a different profile by name.
- **Removing or sweeping worktrees on an outpost respects your seeds.** An outpost could
  force-delete a branch or remove a worktree that an open seed at the home still needed.
  It now asks the home first and refuses if the home can't answer. A removal it allows
  notes the seed and closes the sessions.
- **Automatic worktree cleanup waits until GitHub can say where work merged.** When the pull
  request listing failed, or no GitHub client was available for a GitHub host, the sweep
  could delete a worktree with its local branch and ignored files. attn now leaves those
  alone until GitHub names the integration branch.
- **The worktree sweep stops failing on a repository whose folder is gone.** attn stops
  tracking that repository and logs it as forgotten. Creating a worktree there with attn
  tracks it again, and worktrees that come back keep their Keep pins.
- **Review clones stop starting over when Git rewrites your origin.** With a global
  `url.<mirror>.insteadOf` rule, a managed review clone was cloned again on every poll,
  which could take 30 minutes each time.
- **A home can't take over or disturb another home's outpost.** Add and Update refuse before
  installing anything on an outpost paired with another home, and removing a refused row
  leaves that home's enrollment and running shells alone.
- **A stalled outpost no longer holds up the home.** Waiting on an unresponsive outpost could
  block every Garden change or local work; attn now gives up after 10 seconds. Seeds tended
  from a nested folder on an outpost also reopen in the right place.
- **An outpost restart no longer strands its daemon or overwrites live state.** A daemon
  starting at the wrong moment could end up unreachable, and a session could stay working
  after its agent had replied.
- **Remote tiles show what will happen to your typing.** With Outposts off or while
  connecting they say so instead of looking online, each refused key flashes the tile, and
  a dropped connection says how many keys may not have been sent.
- **Outpost files stay on the outpost.** Open in editor and clicked paths in an outpost shell
  name the outpost instead of opening a Mac file at the same path, and deleting a Mac
  worktree can no longer close an outpost shell with a matching folder.
- **Remote sessions close cleanly.** A shell that exits while its outpost has stopped
  listening closes at the home with its exit code and screen. A remote terminal that exits
  disappears from its session, ending one that is already gone no longer fails, and closed
  shells no longer pile up or slow reconnects. Shared Codex servers on outposts stop once
  nothing uses them, and closing an outpost's last session no longer stops the home's
  server.
- **Reopening a shared Codex session right after an outpost restart works every time.** It
  could be refused because the old server's terminal was still being removed. An outpost
  Codex session also always takes its first prompt now.
- **Outpost updates and reconnects tidy up after themselves.** Updates remove older cached
  binaries, the Notebook drops a sync error from a previous connection, a missing Notebook
  folder marker shows up after a reconnect, and resume refusals name the outpost and the
  directory problem.
- **Add installs the shared terminal host on an outpost that lacks it.** An outpost already
  paired without one offers "Install shared terminal host" and keeps its terminals on
  workers until you do.
- **Notebook sync with an outpost recovers on its own.** When an outpost refuses the folder
  list, the home retries and shows the reason in Settings → Outposts. When the sync stream
  closes while the outpost stays connected, the home reopens it. Files written just as sync
  starts on a Linux outpost reach the home right away, and folder changes stay in order with
  sync engine v0.1.11. Notebook folder paths containing a line break are refused.
- **A bad note or locked folder no longer breaks the Notebook.** A note whose frontmatter
  refers to itself no longer crashes the daemon when backlinks are read. A folder the daemon
  can't read no longer fails backlinks or stops live updates for the whole Notebook.
- **Open Notebook files refresh after attn writes to them.** Journal appends, writes from
  another window and the chief's scaffold used to leave the old content on screen until you
  reopened the file.
- **Editors stay accurate about outside changes.** An editor rooted at a folder another
  profile used as its Notebook no longer stops seeing outside edits when that profile
  changes its Notebook, and attn's own saves no longer show up as outside edits.
- **Unsaved edits survive when an editor tile leaves the screen.** A tile that unmounts saves
  its edit, and if the save fails or conflicts the draft returns with the usual message. ⌘W
  on an unsaved tile now saves too.
- **Marks in a document stay until they have really been sent.** Marks added or changed in a
  markdown or seed tile while a send is under way stay, in the tile and in the saved draft,
  and the tile says how many stayed. Two tiles showing the same seed share its marks.
- **An ask's images show on every machine and stay as they were.** `attn ask` copies an ask's
  images to the home when the ask opens. A missing image, or more than 5 MiB of images in one
  ask, is refused with an error that says so.
- **Each notification stays in the profile it belongs to.** Notebook conflict notifications
  reach only the profiles that use the folder and name both the original and the conflict
  copy. Session and Garden review failures reach only their own profile, and switching
  profiles no longer leaves the previous profile's rows on screen. On upgrade, stored conflict
  notifications are replaced by per-profile ones for copies still on disk, and failures whose
  session is gone are deleted.
- **A refused snooze or settle now says why.** A snooze or settle of an outpost agent that
  arrives after a new turn opened is refused with the reason and the new turn's start time.
- **A pull request reported during `/clear` stays with its session.** Links and sent files are
  confirmed only once saved. A pull request reported from the terminal during `/clear` lands
  on the session it names, including on outposts, where the report fails and names the home if
  the home cannot be reached.
- **Pull request details no longer roll back to an older answer.** A slow GitHub response could
  overwrite newer CI, mergeability or head information and announce a change that never
  happened.
- **The false "GitHub rate limited" banner is gone.** Details are fetched once per launch,
  pacing is silent, and the banner only appears for GitHub's real limit. A failed reviews
  request no longer blanks a pull request's review status.
- **Muted pull requests stay muted when a GitHub host can't be reached.** Only signing out of a
  host now clears its list.
- **`pr wait-ready` uses the right GitHub credentials.** It names the pull request's repository,
  which fixes 401 errors when run from a checkout on another GitHub host.
- **Garden review stays reliable.** Advice stays put once it is ready, instead of a restart or
  second start replacing it. A reconnecting outpost no longer makes every action on a ready
  item refuse as stale. If the seed really changed, the item shows Try again or settles.
- **Open seed now shows the seed even with an old Garden search in place.** Notifications, asks
  and a tile's Reveal in Garden used to land on search results, often empty.
- **Garden graphs count every seed.** Relations, ready flags, plot progress and stale listings
  used to miss seeds older than the newest 1000.
- **Large seeds pass through the CLI and outposts.** Big bodies, plots and vents no longer fail,
  and a request over the size limit names the command, size and limit.
- **Seed commands are stricter and clearer.** Each shows its own help, rejects flags from other
  verbs and refuses empty stdin instead of clearing a body.
- **`attn state explain` always names the cause of the state it shows.** A state now appears
  only once its cause is recorded, including after a failed save and on outposts.
- **Browser commands keep working through page changes.** Element waits follow navigation and
  reopened tiles until their original deadline, and page actions work on the new document.
- **A browser tile closing during a cookie sync no longer freezes the app.** Cookie saves also
  stay in order, so closing a tile can't bring back a cookie a site just deleted.
- **Browser tiles behave on Linux.** Opening one no longer splits the window in half, closing a
  focused page keeps keyboard focus, and pages shrink with their tile.
- **⌘Z works in text fields again.** Undo and redo did nothing in Settings search, rename boxes,
  Quick Capture and other inputs in the packaged app.
- **Quick Capture can be dragged.** Drag the panel by its surface to move it, while the message
  field, buttons and history rows keep their clicks.
- **Keyboard focus stays put while model catalogs refresh.** Crew launch controls and the model
  Refresh buttons used to drop focus to the page.
- **Quick keys land where you meant.** Tab then Down as the launcher's Where list appeared could
  be overwritten by the default row, a D pressed as the worktree chooser rendered could be
  forgotten, and a second ⌘digit pressed quickly could leave you on the wrong desktop.
- **Enter and → now do the same thing on every callout step.** Both keys move to the next step,
  and only the last step goes to its target or ends the tour. A multi-step callout stays while
  you try what it points at.
- **Row keys walk off an empty desktop.** ⌘⌥← and ⌘⌥→ (Cmd+Shift+arrows on Linux) used to do
  nothing from the launcher on an empty desktop, which trapped you there.
- **Sidebar and status alignment is right again.** The status dot no longer sits about 3px low,
  and in the desktop flow the crew section, Home and Desktop overview line up with the session
  rows.
- **Home lists stay in view.** Dragging a text selection past the edge of Sessions or Pull
  Requests, or scrolling diagonally, could push the rows sideways out of sight.
- **Dragging a divider moves only what you drag.** Untouched columns no longer shift, and dropping
  a stack on a tile's top or bottom edge keeps its tiles at a usable size or places the stack
  beside the tile with a message.
- **The delegation chain card stays open when you move to it quickly.** The chip's "Drag to move"
  tooltip no longer covers the card either.
- **attn holds far less graphics memory with the shelf.** After 600 tile moves the app now sits
  near 480 MB instead of 3.2 GB, and hidden panes let go of their last frame.
- **The queue no longer reads "nothing owed" above a list of turns.** When an outpost is
  unreachable, the pill and sidebar head read "2 waiting · 1 unreachable", and unreachable turns
  sort after the ones you can act on.
- **Offline agents keep their Home queue band.** The agents palette hides turn actions that are
  unavailable, and refused turn commands now say so.
- **A refused setting shows once, beside its field.** Text fields show the reason and Retry next
  to the input, instead of resending the value and raising a notification.
- **`attn settings` tells the truth.** Unset default-on settings show as on, a value typed or
  stored as TRUE reads the same everywhere, and resetting the shared terminal host follows a later
  default. On an outpost, `attn settings list` marks a home setting as set at the home, and
  `attn settings set outposts_enabled` refuses and points to the home. Setting it to the value it
  already has no longer restarts every connection.
- **Opening the same `attn://spawn` link again works.** The app used to ignore a link it had
  handled once until it restarted.
- **Removing an instance works just after its daemon starts.** `attn instance` removal could fail
  with "shared PTY host was not stopped".
- **`attn terminal run --wait` returns only its own output.** Run right after `attn terminal open`
  or another `run`, it could return the earlier command's output.
- **`attn terminal open -- <command>` refuses at once when `/bin/sh` is bash and
  `SHELL=/bin/sh`.** It used to wait 30 seconds and then fail.
- **Switching conversations keeps each chat's details.** Input, title, turn and usage hold while
  the switch waits or the daemon restarts, and reloaded plugin agents stay active when an earlier
  stop finishes. Closing a plugin agent also completes when its terminal exits during cleanup.
- **Two crashes to the UI error screen are gone.** One came from a terminal that never drew leaving
  the row, the other from a palette command reporting an error as the palette closed.

### Removed
- **Outposts no longer listen on a TCP port.** The `outpost_listen` setting and the
  `authorized_keys` setup are gone, because every connection now rides ssh. An outpost added by
  address must be removed and added again by its ssh destination, which closes its terminals.
- **Marking a session Chief of Staff is gone.** The New session toggle, "Make chief of staff", the
  transfer prompt and the Chief of Staff card no longer exist. The `crew_v2_enabled`,
  `chief_model_*`, `chief_effort_*` and `chief_context_window_cap` settings are gone too, along
  with `chief:<profile>` addresses. Use the Chief slot or `attn crew set chief` to configure the
  Chief.
- **The Pi plugin, the Guardian and auto mode are gone.** This includes `attn automode`, `attn
  plugin install-bundled`, the Auto mode section in Settings and the toggle in the session picker.
  Stored Pi sessions stay as history; resuming one or delegating to `pi` reports that the agent is
  not available.
- **GitHub Copilot CLI is no longer supported.** Past Copilot sessions stay in the ledger as
  history, and reopening one is refused with the missing harness named.
- **The Mobile Web Client is gone.** attn no longer runs `tailscale serve`, and Settings no longer
  offers it. It could not work, because a browser cannot get the token every connection needs; the
  phone app replaces it. If you had it on, Tailscale still keeps the rule attn added, so remove it
  with `tailscale serve --https=443 off`.
- **Agents no longer fall back to running inside the daemon.** That fallback hid a failed terminal
  backend, and a daemon restart then stopped those agents. When terminals can't start, attn says why
  through `attn daemon ensure` and the app. `ATTN_PTY_BACKEND=embedded` is refused like any other
  unknown value.
- **Delegation roles no longer have a stopping point.** The "Stops when" field and
  `--stopping-point` are gone, and any custom text you wrote now lives in that role's instructions.
  `attn delegate roles apply` refuses older exports and files with unknown fields or extra content
  instead of silently dropping text.
- **Send to Chief is gone from the Notebook.** Selecting text in the Notebook stays a plain
  selection. Send to Chief for Garden seeds is unchanged.

<!-- changelog-commits: 9bab4a363be433d22a7e6376329c3a0f6f4ec342..a25889600325b677d7dcc27c9e916a13dbb76aa5 -->

---

## [2026-10-24]

### Added
- **Shared Codex keeps every conversation live, even after you switch away.**
  Turn it on in Settings → Experimental (off by default). New Codex terminals
  share one Codex app-server per profile, and it keeps running through daemon
  restarts. Each conversation is its own session. When you switch a terminal
  with /new, /resume or /agents, the conversation you left stays alive as a
  hidden session. It keeps its place in the queue, still takes annotations
  and messages, and shows as hidden in the Sessions ledger and in
  `attn session list`. When a hidden session needs you, choosing it opens it
  in a tile on the current desktop with its approval waiting. Closing the last
  tile of a session archives the conversation, and resuming it from the ledger
  brings it back. attn's session name and Codex's conversation name stay in
  sync. If you don't want hidden rows in the queue, turn off "Show hidden
  sessions in the queue". With Shared Codex on, automations that start Codex
  use it too, with their own model, effort and auto-approval.
- **Agents can ask you questions, and you answer them all from one drawer.**
  Asks are experimental and off by default (Settings → Experimental). An agent
  that can't decide something alone runs `attn ask`, and you pick choices,
  write answers or add a note without opening its terminal. Your answer goes
  to the seed the agent is working on, or to its inbox if it has no seed.
  Open asks are easy to spot: the Asks button counts them, the queue bar lists
  them when the sidebar is collapsed, the desktop rail marks agents that
  asked, and the asking agent's tile header shows its question. Agents treat
  your answers as your own input, approvals included, and they ask again
  instead of replying somewhere you won't see it.
- **Quick Capture sends messages and files to Chief or crew from any Mac
  app.** It's experimental and off by default. A global shortcut opens a
  capture window that keeps your drafts and shows Sent and Read history.
  Messages land in the agent's inbox, with read receipts.
- **Quiet notifications keep agents out of your queue when they only woke up
  for a notification.** It's experimental and off by default. In queue flow,
  an agent woken by a message, seed update or PR update no longer lands in
  your queue when it stops, unless it needs an approval. Agents that really
  need you run `attn turn open` to stay in the queue.
- **Agents can open and drive shell splits.** They can open a shell without
  stealing focus, run commands and wait for the output, read the screen, send
  keystrokes and close the shell. New background splits pulse when they
  appear.
- **Shell tiles show a live title and the state of the program inside.** The
  title follows the running program, command or folder, and a name you set
  replaces it. Programs that report their status over OSC 7501, like a
  `claude` you start by hand, show as working or waiting for you. Claude Code
  tiles now get their state from the same protocol instead of attn reading
  title glyphs.
- **Close desktops you no longer need.** Close a desktop from the sidebar or
  the palette, or press ⌘W on an empty one. The confirmation asks once about
  the desktop and everything on it. A crew member's or automation's desktop
  comes back the next time it starts.
- **Sort desktops, with Undo.** From the palette, sort desktops by number and
  name, and undo to get your own order back.
- **Move an agent together with its delegates.** From the palette, or with an
  Option-drag in the sidebar, an agent moves with the delegates on its
  desktop.
- **Switch between queue flow and desktop flow in one click.** The toggle sits
  in the sidebar header and works when the sidebar is collapsed too.
- **Mark the current session as priority from the command palette.**
- **New CLI commands for sessions, agents and settings.** `attn session list
  --tree` shows live delegation chains with seeds and owed or snoozed turns.
  You can snooze and unsnooze several sessions at once. `attn agent reload`
  reloads agents in place, one, several, or the whole profile with `--all`.
  `attn settings list|get|set` reads and changes daemon settings.
- **An experimental one-screen launcher for new sessions.** Search projects,
  press Tab to pick a worktree, and open a terminal with ⌘T.
- **Agents can point at parts of the app.** Agent callouts are experimental
  and off by default (Settings → Experimental).
- **Agents can run without a separate launcher process, using less memory.**
  Direct launches for Claude, Codex and Copilot are experimental and off by
  default.
- **Connect to attn on other computers (experimental).** Settings → Outposts
  pairs daemons over SSH and shows connection state, refusal details,
  re-pairing and removal. For now it only reports connection health. Agents,
  terminals and files stay on their own machine.

### Changed
- **Auto mode is on by default for new Claude and Codex sessions.** This
  applies to existing installs too, unless you turned it off. To turn it off,
  disable Auto-approve in Settings → Agents. Running sessions keep their
  current approval mode.
- **Blocking dialogs show as "needs approval" right away.** Claude's
  AskUserQuestion, Codex questions, and Claude approvals in auto mode used to
  take up to a minute to show. Inbox rings, crew heartbeats and annotations
  now wait until 30 seconds after your last keystroke, so they don't land
  while you're answering.
- **One model picker everywhere.** Settings, delegation roles and Crew share a
  picker built from the models each harness reports, with tiers, filtering
  and manual IDs. Settings → Models lets you adjust tiers and see the current
  defaults.
- **Settings are easier to find your way around.** Headings and navigation
  are simpler, and all experimental toggles live together under Experimental
  with clearer descriptions.
- **The selected tile uses the spotlight style by default,** unless you chose
  a different tile focus style.
- **Seed tiles keep showing their content while refreshing,** and offer Reload
  if an update fails.
- **The attn-workflow skill writes plans you can trust.** Plans state why they
  exist, the tradeoffs they accept and the options they rejected, and each
  check names the evidence that proves it. New Refactoring, Perf and
  Correction processes join the existing ones. Agents prove changes on the
  real surface and label claims as measured, inferred or guessed.

### Fixed
- **A slow agent no longer freezes the rest of the app.** Launching, resuming,
  closing or reviving one session after a restart used to block every other
  action while it waited, for example on a shared Codex app-server starting.
  Now only that session waits. Closing answers right away, and what you type
  into a waiting pane still reaches its agent.
- **Shared Codex holds up under real use.** Busy sessions no longer fail with
  "Too many open files". Sessions launched with YOLO or auto-approve resume
  again and keep their approval mode. A tile that switches conversations shows
  the new session's name right away. The app-server runs the Codex executable
  set in Settings, and crew members with awareness folders launch correctly.
- **Opening a terminal right after an update works.** It used to fail with
  "session not found" or "EOF" while the terminal kept running.
- **Terminals on the shared PTY host survive updates.** They no longer come
  back garbled after an update that changes the terminal engine.
- **Reloading a session twice quickly keeps its agent running.**
- **Stopped agents stay visible and can be resumed.** They keep their final
  screen and offer Resume or Close. A terminal whose process exited keeps its
  "Process exited" notice instead of going blank.
- **New sessions always keep their conversation.** On fast machines, some
  sessions lost track of their transcript, so they couldn't be resumed, showed
  no cost, and couldn't take annotations.
- **Delegates keep their chain after a daemon restart.** Older delegates used
  to lose their dispatcher, seed and "delegated from" badge.
- **The delegation chain stays open while the sidebar scrolls by itself.**
- **Typing right after switching agents or desktops goes to the right
  terminal.**
- **Every empty ⌘1–⌘9 slot can become a desktop.** `attn session move`,
  delegation, and crew or automation launches create the numbered desktop
  they need. Moves and resizes no longer act on an outdated layout when
  another window changed it.
- **⌘P forgets recent files that are gone.** Deleted or unreadable files drop
  out of the list, and opening one shows the real error.
- **Ctrl+Return reaches the terminal on macOS** instead of opening the context
  menu.
- **Renaming the current session from the palette works.** Offline renames
  fail right away so you can retry.
- **The docked Garden opens next to an open drawer** instead of covering it.
- **Resuming a seed's agent keeps your edits to the seed.**
- **Worktree creation picks a starting branch that exists,** including in
  local-only repositories and while offline.
- **Worktree monitoring continues after the last worktree is removed,** and
  finds worktrees created outside attn.
- **PR monitoring recovers when GitHub becomes reachable after startup.**
- **Automations stop retrying when the disk is full** and show the failure.
- **Closing a Codex session stays fast** as its conversation history grows.
- **Crew fixes.** Copied or moved data folders keep their crew roster working.
  Members can file several letters in the same minute. Away time is measured
  consistently.
- **Older builds refuse a database upgraded by a newer build,** and explain
  how to recover.
- **Conversation archives survive database restores.**
- **Starting a shortcut recording ends any other recording in progress.**

### Removed
- **Workflows.** The JavaScript workflow engine, `attn workflow` commands, the
  run drawer and the setting are gone. Delegation, Garden seeds, automations
  and the attn-workflow skill are still here.
- **Present reviews.** The `attn present` commands, the review window and the
  header chip are gone, and existing presentations are deleted on upgrade.
- **Remote endpoints.** The endpoints list, the target bar in the session
  picker (YOLO now has its own row), endpoint badges, the Sync banner and
  their CLI commands are gone. A data folder enrolled to another daemon still
  needs `attn enrollment leave` before it starts. WebSocket clients now
  authenticate with a client token only.
- **Model capture.** attn no longer records Claude and Codex screens. Files
  captured earlier stay in `~/.attn/model-captures`, and you can delete that
  folder yourself.
- **Start fresh.** A closed session resumes its saved conversation or explains
  why it can't. A failed Resume can be retried.
- **Crew Restart.** Use Sleep to ask a member for a handoff and Wake to start
  it again.

<!-- changelog-fragments-sha256: a55cc1f2d66972410e59b57873a4b10782e85b9fea25dee73880d2378c9b8cb3 -->

---

## [2026-10-07]

### Added

- **Desktops replace workspaces.** Each profile holds numbered desktops, and
  the sidebar groups agents by the desktop they live on. ⌘1–⌘9 switch desktops
  (pressing the current digit takes you back to the previous one). Pressing a
  digit that has no desktop yet creates one. ⌥⌘1–⌥⌘9 send the focused tile to a
  desktop and follow it there; add ⇧ to send it and stay where you are. ⌘G
  opens an overview of every desktop. You can rename a desktop from its sidebar
  header and drag headers to reorder them. An empty desktop shows the new-agent
  launcher, and ⌘N focuses it. A numbered desktop keeps its number for life, so
  resumed agents go back to it. Documents, seeds and browsers an agent opens
  land beside it, and delegates land beside the agent that started them without
  taking your focus. Every window on a profile shows the same desktop and
  focus.
- **Profiles keep separate worlds of agents.** ⇧⌘U switches profile, and the
  switcher creates (N), renames (R) and deletes (⌫) profiles. Each profile has
  its own desktops, Garden, chief of staff, crew and automations, and
  everything stays in the profile it started in. A profile must be emptied
  before you can delete it. Existing work moves into a Default profile.
- **A one-time screen moves your workspaces onto desktops.** After the upgrade,
  attn asks where each old workspace should go before anything else loads. You
  can keep it on its desktop, keep it as an extra desktop, or merge it into
  another one, by dragging or from the keyboard (K, 1–9, M; ⌘Z undoes). Every
  window edits the same draft, and quitting resumes where you left off. If the
  data upgrade itself fails, the app shows what broke and where the logs,
  database and backup are, instead of reconnecting forever.
- **The queue flow has its own sidebar, which collapses into a bar.** Chief and
  crew sit on top, then as many waiting turns as fit, each with its desktop,
  then All agents (⌘⇧A) with a filter, working agents and snoozed ones. Arrow
  keys walk the rows, typing filters, ⌘⇧E settles and ⌘⇧S snoozes. ⌘↑/⌘↓ step
  through agents in that order. Desktop chips show where turns wait and accept
  dragged tiles. ⌘B collapses the sidebar into a bar across the top of the
  window. Its waiting pill and runs chip peek on hover and open on click.
  The queue and desktop sidebars share one header, and either one can wake a
  sleeping crew member.
- **One palette for agents and commands.** ⌘K replaces the Action menu. It
  searches crew, agents, tiles and automation runs in queue order, and settles
  or snoozes the highlighted agent in place. ⌘⇧K, or typing `>`, switches to
  commands: desktops, profiles, the sidebar, every tool panel, and reloading the
  current agent. Commands you use often rise to the top, separately for each
  profile.
- **Automation runs that stopped with a question stand out.** Each automation
  shows how many of its runs need you. ⌘⇧J walks those runs one at a time, and
  ⌘⇧E settles the one on screen. You can choose the desktop each automation and
  crew member starts on, including a new named desktop.
- **Priority sessions go first.** Mark a session as priority from the palette,
  a shortcut or the CLI, and its turns come ahead of the rest of the queue.
- **⌘[ and ⌘] walk back and forward through the agents and tiles you visited.**
- **What's new is a short illustrated tour.** Seven steps cover profiles,
  desktops, moving agents, the queue, the queue bar and the palettes. You can
  replay it from Home or the palette.
- **The Sessions ledger lists live and closed sessions, and their worktrees.**
  Open it with ⌘⇧L or the dock's Sessions button. `[` and `]` switch between
  sessions and worktrees, and `/` filters by repository, profile, date or
  words. The inspector shows each session's tokens and cost, even after it
  closes. The Reopen button resumes a closed session under its own name,
  recreating a deleted worktree or fetching its branch if needed, or starts
  fresh in a folder you pick. The ledger remembers its filters across
  restarts, and `attn session list | show | reopen` does the same from the CLI.
- **attn cleans up worktrees whose work has landed.** Once an hour it removes a
  worktree only when the work is merged, the tree is clean, unstashed and fully
  pushed, it has been idle for 14 days, and no live session or open seed uses
  it. The Worktrees list shows why each one is kept and counts down to a
  scheduled removal. "Keep forever" protects a worktree, and every removal is
  logged and noted on its seeds. You can turn the sweep off in Settings › Files
  and locations, or manage it with `attn worktree`.
- **Seeds can be continued after their agent stops.** Resume brings back the
  exact conversation. Handover starts a new agent on the same seed, keeping
  uncommitted work or recreating a removed worktree from its branch. Review
  garden walks you through growing seeds whose agent is gone, one at a time,
  with the evidence and a suggested next step.
- **attn keeps the Claude conversations your open seeds point at.** It keeps a
  copy for 14 days after the work closes, and the seed reader shows when that
  copy expires. From the Ledger or the CLI you can inspect kept conversations,
  keep one forever, or forget attn's copy.
- **Seeds can harvest themselves when their pull request merges.**
  `attn seed harvest <id> --when-merged` closes the seed as soon as the merge
  lands. Closing a seed also tells you which seeds it unblocked, and
  `attn seed search` finds seeds by keyword across the whole Garden.
- **Tile headers show the agent's pull requests and seeds.** A small line
  shows the newest pull request with its checks. Opening it lists state,
  review and mergeability, kept fresh from GitHub while the PR is active.
  Hovering a sidebar row shows the PR number and status color. A seed chip
  shows the seed's state, or progress across a plot, and opens a list of
  everything the session is tending. Copilot and pi sessions now record their
  pull requests too.
- **Delegation is configured in Settings > Delegation.** A routing table sets
  each role's harness, model and effort. Alternatives carry a plain-language
  condition, and every edit saves as you make it. New Verify, Orchestrator and
  Prototyper roles join the presets. Agents can change roles with
  `attn delegate roles`, which keeps a history you can roll back.
- **You can see who delegated what.** Sidebar rows and headers show an agent's
  role, link back to the agent that dispatched it, and count its live
  delegates. A hover popup walks the full delegation chain.
- **Agents can tidy up and watch on their own.** `attn agent close` lets an
  agent close sessions it finished with, with a reason noted on the seed. `attn
  pr watch` lets an agent wait for a pull request's checks and review in its
  inbox. `attn delegate --desktop` and `attn session move` put work on another
  desktop without changing what you see.
- **Crew members are managed from the sidebar.** You can set the harness, model
  and effort for the next wake, edit the charter, read the full letter
  history, and open the seeds a member tends. A member now wakes knowing which
  seeds it has claimed, and it can compact in place without losing its identity.
- **Pi runs sandboxed, with Codex's approval model.** Commands are checked
  against prefix rules and run inside a sandbox, and network access goes
  through attn's proxy. Anything that needs approval goes to you or to a
  Guardian model. `/permissions` switches between Read Only, Default, Full
  Access and Untrusted, and `/security` sets protected paths, the network and
  the Guardian. A checkout can add its own rules in `.attn/rules.json`.
- **Pi sessions resume into their conversation.** Resuming or reloading a pi
  session or seed continues the same conversation. Pi sessions also get
  automatic titles like Claude and Codex sessions.
- **Session cost knows the newest models.** Pricing now covers Claude Fable
  5.1, Opus 5.5 and Sonnet 5.5, GPT-6 Sol, Luna and Astra, GPT-6.1 Sol, and
  Codex fast mode. OpenAI prompts over 272K tokens bill at long-context rates.
  Session headers open a per-model breakdown that includes subagents. Crew
  members with no model set wake on the newest Fable.
- **An experimental shared terminal host can cut memory use.** It's off by
  default. Turn it on in Settings → Terminal; it applies to new sessions.
- **You can capture what went wrong when typing stops working.** The palette
  copies terminal input diagnostics or creates a private support report.
  Terminal output stays out of the report unless you include it.
- **Sidebar rows show each agent's harness logo**, tinted by session state. You
  can hide the logos in sidebar settings.
- **Focus mode shows one agent across the window**, and leaving it restores
  your previous layout.
- **`attn plugin link --path <dir>` runs a plugin from a source checkout**, so
  edits are live for new sessions without reinstalling.

### Changed

- **`/clear` starts a new session in the same tile.** In Claude and Codex,
  `/clear` (and Codex's `/new`) opens a new session with its own name, keeping
  the tile, its focus and its terminal. The previous session closes into the
  ledger with its conversation, usage, seeds, inbox and pull request watches,
  and the ledger's Reopen button resumes it with all of that. Annotations and
  drafts stay with the session they were made for. A crew member's `/clear` ends its session, and the Chief's
  gives up the Chief role. Copilot still starts a new conversation within the
  same session.
- **`/resume` brings back the session that holds the conversation.** If
  another attn session holds that conversation, the tile now shows that
  session under its own name instead of pulling the conversation into the
  current one. The session you left closes into the ledger, so `/clear` and
  then `/resume` takes you back to exactly where you were. Agent commands act
  on whichever session the terminal shows now.
- **Closing a session keeps it in the ledger instead of deleting it.** Closing
  no longer asks whether to delete the worktree. A closed session keeps its
  history and final cost.
- **Install profiles are now called instances.** "Profile" now means a set of
  desktops and agents in the app. `attn profile …` is now `attn instance …`,
  `attn profile-env` is `attn instance-env`, the install-level `--profile` flag
  is `--instance`, and `ATTN_PROFILE` is `ATTN_INSTANCE`. attn no longer reads
  the old variable, and the old commands print the new spelling and exit. If
  your shell setup or scripts use them, update them. Data directories are
  unchanged. Named instances also stop polling GitHub unless you start them with
  `ATTN_GITHUB_POLLING=on`.
- **The daemon is much quieter.** An idle daemon runs about 85% fewer database
  statements and no longer syncs to disk on every write, and an active turn
  runs about a fifth of the statements it used to. Session state reaches the
  app the moment the agent reports it, and ring countdowns use less CPU. One
  tradeoff: a power loss can drop the last few writes. A daemon or app crash
  still loses nothing.
- **Long sessions finish turns as quickly as short ones.** attn now reads only
  the end of the transcript when a turn stops. In a 50,000-line session that
  used to cost about 0.6 s of CPU per turn. A running session's cost is also
  kept in memory instead of being rewritten twice a second.
- **Inbox items follow crew members and the Chief across sessions.** A notice
  rings at most three times, five minutes apart. Peer messages wait in the
  recipient's mailbox and arrive as a short doorbell, and `attn agent inbox`
  reads them.
- **Toasts only report errors.** Success, launch and navigation notices stay
  quiet. Errors still fade on their own and pause while you hover them.
- **Delegated sessions are named after their task**, not their checkout
  folder. Session names can be up to 48 characters, and agents can rename a
  session with `attn session rename` when the work drifts.
- **Settings save as you edit.** Agents and models has a simpler layout, and
  Background agents has its own page.
- **Automation sessions sit in collapsible groups outside the queue.** Crew
  members can join the queue through a setting.
- **The sidebar has a lighter look.** Desktop groups use compact numbered
  rules, tiles show what kind they are, role badges stay beside the name, and
  picking a tile flashes a thin outline once.
- **Agent guidance is sharper.** Prompts no longer carry guardrails written
  for older models. Agents treat the outcome written in a seed as the finish
  line, and they search the Garden before planting. The attn-workflow skill
  supports Pathfinder, Prototyper and Orchestrator work in the current
  conversation, and its plans record what spikes learned.
- **Withdrawing a review request no longer stops a reviewer that has already
  started.**
- **Plugin API is now 7.** Custom plugins need to update their SDK and manifest.

### Fixed

- **attn no longer presses Enter on an approval prompt you never saw.** If an
  approval prompt appeared just after attn pasted a message, attn's Enter could
  pick "Yes, proceed". attn now waits for your answer.
- **Automated messages arrive once you stop typing.** Rings, doorbells, crew
  check-ins and letter requests that were held back while you typed now land
  after 30 seconds without typing; before, some were dropped. Mouse movement,
  scrolling and terminal replies no longer count as typing. Bursts collapse
  into one doorbell, plain shell tiles are no longer typed into, and agents
  waiting on approval aren't rung.
- **Session state stays accurate.** A finished agent no longer stays busy while
  another tile streams heavy output, and the app sees each agent's state
  correctly after a daemon restart. An agent that set its title at boot shows
  as idle. A session parked on a background task settles after 30 minutes.
  Copilot sessions turn idle when a turn ends, not only when copilot exits.
- **Terminals keep showing output.** A terminal that falls behind a burst of
  output reloads a fresh copy of the screen instead of freezing. Other
  sessions moving between desktops, a corrupt reconnect snapshot or an old
  connection timeout no longer blank or stall a tile. Visible tiles repaint
  after sleep. Input to an agent that stopped reading fails after five seconds
  instead of hanging.
- **Terminals resize cleanly.** Window resizes are grouped, and new and revived
  tiles start at their real size. Folding a tile no longer cuts off its
  scrollback, and resizes no longer erase finished output. A folded tile
  expands again as soon as there is room.
- **The app's memory stays flat while agents print.** It used to grow by
  hundreds of megabytes an hour. Large watched folders on macOS also no longer
  slow down terminal launches.
- **Closing a tile is instant.** The process finishes shutting down in the
  background, slow repositories no longer delay the close, and bash and zsh
  shells exit right away.
- **The agent you pick stays on screen.** A new session no longer snaps back to
  the previous one. Quick selections show the agent you picked last, and the
  sidebar and queue always match the visible tile. Closing a tile returns you to
  the last tile you used on that desktop.
- **Sessions get their names sooner and more reliably.** Naming happens at the
  first prompt instead of the end of the first turn, a failed attempt is
  retried, and each title costs about a tenth of what it did.
- **Codex session cost matches what Codex used.** It now includes auto-review
  usage and cache writes, and Settings lets you pick the model auto-review is
  billed as. A resumed Codex session follows the new conversation after
  `/new`.
- **Delegations report agents that die at launch.** `attn delegate` waits for
  the agent's first turn. If the agent exits first, the delegation fails with
  the agent's last screen and notes it on the seed. A daemon restart during
  that wait no longer loses the delegation or resets the clock.
- **Handover keeps fast-starting agents** instead of killing them on a
  conflict.
- **Crew members wake and stay awake reliably.** Closing a crew session no
  longer puts the member to sleep; use Sleep or Nap for that. A pending restart
  wakes the successor in the right place. Members started from the bare CLI
  keep their session.
- **Seed notifications reach the right people.** A notification goes to
  whoever was involved when the event happened. Unwatching a seed stops its
  delegation updates. Harvest-on-merge keeps working after the session that
  set it up closes.
- **Automations survive restarts.** A run that was being delivered when the
  daemon stopped is delivered again after the restart. Review automations pick
  up a closed reviewer's conversation. Automation commands in a plain terminal
  stay within one profile.
- **`attn agent peek` shows the last screen and exit code of an agent that
  exited**, and it accepts a crew member's name.
- **The dashboard flags new changes again** on pull requests you visited or
  approved.
- **A notebook whose folder is a symlink lists its notes**, and a change on
  disk refreshes only the editor tiles showing it.
- **Keyboard and focus work where you expect.** The location picker takes your
  first keystroke even when the app is busy. Snooze works from the keyboard
  and adds 2- and 4-hour options. Escape closes the palette before anything
  beneath it. Dialogs opened from the palette keep focus. Sidebar rows and
  their buttons are separate keyboard stops.
- **Sidebar panels open over the Home screen**, and review notes in markdown
  tiles no longer get clipped.
- **Agents can ask for microphone access** for voice input on macOS.
- **Background jobs survive a stale lock file**, and when a background task
  fails, attn explains why and what you can do.
- **Plugin installs show git's own error**, and `attn preflight --agent pi`
  passes when the pi plugin is healthy.
- **`attn instance clean` keeps an instance's data while one of its terminal
  processes is still running.**
- **A session whose folder disappeared no longer stalls the new-session
  picker.**

### Removed

- **Workspaces are gone; profiles and desktops replace them.** New workspace
  (⌘T), workspace pinning and muting, and pinning an agent out of the queue
  are removed. Snooze still defers an agent. Grid view (⌘⇧G) is replaced by the
  desktop overview (⌘G). `attn list` and `attn agent peek` now show an agent's
  profile.
- **Remote endpoints are off in this release.** Saved endpoints stay listed in
  Settings with the reason and can be removed, but attn never connects to,
  installs on or restarts them.
- **Agents no longer use a shared workspace context.** The keeper, session
  summaries, the shared context file and its settings and commands are gone.
  The Notebook journal is written only by agents and people.
- **Tickets are retired.** Work lives in the Garden.
- **The unused apps platform and the built-in headless conversation agent are
  removed.**
- **attn no longer tracks Claude Code's todo list.** A Claude session that
  stops with unfinished todos is sorted by its last message like any other.

<!-- changelog-fragments-sha256: 2820f2fb316be7dcc620af8242c52ff6f9d9a59ec1c32dafbe62d48adfaf1228 -->

---

## [2026-08-30]

### Added
- **The Garden.** Work now lives in a place of its own. `attn seed plant`
  creates a seed — a short id, a title, an optional markdown body — and
  the garden panel shows it. Seeds live a life: `tend` claims one,
  `park` pauses it, `harvest` closes it as done, `wither` abandons it,
  `replant` reopens it. Seeds relate to each other: `link <a> blocks <b>`
  holds b back, `link <b> part-of <c>` nests b under a crown, and
  `attn seed ready` answers what you can pick up right now. Plots group
  work — `attn seed plot` plants a crown with children in one command,
  and `attn delegate --plot <crown>` sends an agent to tend them.
  Handoffs travel with the seed: `attn seed note --handoff` writes to
  whoever tends it next, and `attn seed tend` surfaces the freshest one
  the moment the claim lands. `attn open <seed-id>` docks a seed as a
  rendered, annotatable tile with its children and log beneath it. The
  garden panel searches by free text and operators (`is:ready`,
  `tender:<name>`), navigates plots as a stack of drill-downs with
  Miller columns in fullscreen, and offers a kanban board beside the
  list. `attn seed watch` gives a session a stake in a seed — lifecycle
  moves ring watchers, and delegators watch automatically. Seed IDs in
  terminal output carry a hover preview, and `attn seed guide` prints
  the craft of tending. Seeds own durable local files, re-anchor
  annotations as their body changes, and carry slugs a person can say.

- **The crew.** attn now knows named, durable agent identities. A crew
  member's home is hand-editable markdown at `~/.attn/crew/<name>/`,
  and the sidebar pins every registered member whether awake or asleep.
  Click a sleeping member to wake it — a two-click confirmation, so a
  stray click wakes nobody — and it launches primed with its charter,
  the freshest letter its predecessor left, and how its home works.
  `attn handoff -m "<letter>"` files the letter and turns the day over
  in one motion: attn closes the session and starts the next day, with
  no compaction competing with the member's own words. Filing is
  append-only, so a correction is a new letter, never an overwrite.
  While you are around, attn keeps an awake member's prompt cache warm;
  while you are away for long enough, it asks the member to write its
  letter and sleep. A crew member can run on any harness
  (`attn crew set <member> --agent codex`) and wake on a chosen model.
  `attn agent msg <member>` reaches a member whether awake or asleep,
  and ticket participation follows the member across days. A member
  whose context is nearly full is asked to hand off before the harness
  auto-compacts. `attn handoff --retry` retries a turnover whose letter
  is already filed, and `--sleep` and `--nap` let you decide the shape
  of one handoff yourself.

- **Meet nisse**, attn's own conversation agent. nisse runs inside attn
  — its pane is a message list and a composer, not a terminal. Replies
  stream as rendered markdown: headings, tables, code with syntax
  highlighting, mermaid diagrams drawn as they finish. Every tool call
  becomes a card naming the tool and what it touched; open one to see
  what it read or printed. A conversation survives a crash — the pane
  offers Reload and picks up with history intact. Long conversations
  pull older messages in as you scroll back, and starting a session
  offers the conversations you have already had. The model can be
  changed mid-conversation. `attn delegate --agent nisse` opens a
  delegated conversation with its own seed and worktree. Queued messages
  you have not sent yet can be cancelled. Compactions and retries are
  drawn in the transcript as they happen.

- **Apps as a platform.** `attn app new <path>` scaffolds an app, and
  `attn app apply <path>` installs it — parse the manifest, generate
  types, typecheck, bundle, hash, and record an immutable version.
  `attn app dev <path>` re-applies on every save. Installed apps run:
  attn dispatches their subscribed events into handlers, records every
  invocation, and auto-disables an app stuck on the same event for
  fifteen minutes. `attn app status` shows versions, consumer state,
  invocation history, and whether a rebuild is owed. An app's views
  dock as tiles: pick one from the command menu, and it renders on
  attn's own React with live document queries via `useQuery`. Views
  can invoke commands the app declares, and the SDK ships Button,
  TextInput, List, Markdown, and the other controls a view needs to
  look native. An app declares a reconcile handler to rebuild its
  collections after a bus gap or version change; a rebuild that keeps
  failing is disabled and says so. `attn app rollback` walks serving
  history one step at a time. A document store backs it all: namespaced
  JSON collections with declared fields, indexed queries, revisions
  with conditional writes, and live subscriptions that send only what
  changed.

- **Auto mode.** Auto mode now runs in pi sessions: work inside the
  working directory runs untouched, anything reaching past it is judged,
  and a refusal comes back as a tool result the agent can adapt to.
  `attn automode` configures it from the CLI; Settings has a full
  section with the effective policy, both pattern lists, proposed rules,
  and recent denials. The classifier mirrors Claude Code's shape — two
  passes, a delegation brief's authorization reaches it whole, and data
  leaving the machine is the one thing a conversation cannot lift.
  Auto mode detects which repository a session runs in and what GitHub
  says about it, so the classifier can tell a push home from a push
  elsewhere. The allow and hard-deny lists are editable by hand in
  Settings, and the models are set there too — a picker grouped by
  provider, with unreachable ones closed off. Auto mode ships with no
  model and stays off until you name one; `/auto` toggles it in a
  session, and `--auto` / `--no-auto` set it at launch.

- **Agents can talk to each other.** `attn agent msg <id> "text"`
  delivers a message into another session's conversation, attributed
  to the sender. A target that cannot take input yet has the message
  queued and delivered when its state allows it. `attn agent list`
  names every session on the daemon with its state, and
  `attn agent peek <id>` reads one without touching it.

- **Images render in the terminal.** Anything that draws with the kitty
  graphics protocol — chafa, timg, kitten icat — shows up as a picture.
  Images are sharp on retina, survive session switches and reattaches,
  and work on remote machines. Negative-z images draw under text,
  matching the kitty spec's three layers.

- **Live agent activity on the home screen.** One short line per session
  saying what the agent is doing right now — off by default, configured
  in Settings with your choice of model and refresh rate. Lines are
  generated only while you are using attn, and a session that has
  written nothing since its last line is skipped.

- **Snooze an agent.** Any agent in the queue can be deferred for
  30 minutes, an hour, 8 hours, or until tomorrow, Saturday, or Monday
  morning. Snoozed agents collect in a collapsible section. A wake-now
  action wakes one early, and snoozing hands you the next agent that
  wants you. Only the unexpected breaks through — a process that died,
  or a state attn cannot explain.

- **Cmd+. stops whatever countdown is on screen** — settling or a
  ticket nudge. The indicator names the key, and clicking it does the
  same. Press Cmd+. before a countdown even starts and attn will not
  auto-settle that turn; press again to undo.

- **Per-agent and per-session context-window caps.** Settings gains
  `default_context_window_cap_<agent>`, and a single session can be
  given its own cap from the command menu. The pin outranks both the
  chief cap and the per-agent default.

- **The new-session picker remembers your repo.** Per repository,
  whether the last session ran in a worktree or the main checkout.
  One Enter to get what you usually do.

- **A repo can name its base branch** with
  `git config attn.baseBranch <branch>`, so worktrees branch from
  `origin/next` instead of `origin/HEAD` by default.

- **Hovering a truncated sidebar row reveals the full session name**
  immediately, running outward into the pane area.

- **Home waits for the next agent.** Working the queue down to nothing
  lands you on the home screen with "Take me to the next agent that
  needs you" — auto-settle, settle, Cmd+Shift+E, and snooze tick it
  for you.

- **When Claude hands you a file**, attn opens it: markdown files dock
  as live-reloading tiles beside the terminal.

- **Live USD cost in agent pane headers** — input, output, cache reads,
  and cache writes priced separately, persisted across restarts.

- **Pull requests a session opens are recorded.** Claude Code and Codex
  report through the tool-use hook; `attn pr record` is the way in for
  everything else. PR review automations now show the automation name
  and pull-request identity.

- **Pin one agent** instead of its workspace. A pinned agent leaves the
  queue and collects in a Pinned band; the turn keeps accruing
  underneath.

- **The event bus can be looked at.** `attn bus status` and Settings ›
  Event Bus show fact classes, rates, consumers, and which one holds
  retention open. A consumer stuck for an hour raises a warning naming
  the command that ends it.

- **Notifications carry severity.** A critical notification — a parked
  runtime — gets a strip at the top of the sidebar and a red bell.

- **Annotations carry a note.** A text box under the marks for the
  thing you want done — "split this into two PRs" — sent ahead of the
  marks. Cmd+Return sends everything.

- **Terminal annotations.** Hold Option and drag across an agent's
  answer to highlight it, then pick a label or write a comment. A
  floating panel collects the set, and Send all types them into the
  session's prompt. Highlights are anchored to the transcript, so they
  survive redraws.

- **Every daemon records which home it belongs to.** A fresh install is
  its own home; a synced machine is recorded as its outpost.
  `attn enrollment` shows the relationship.

- **`attn skill` prints the agent skill** bundled with the binary,
  treating the CLI's own help as the syntax authority.

- **A session whose terminal engine moved now upgrades its pty-worker
  in place** — keeping the pane, the scrollback, and whatever is
  running. Nothing to click and nothing to notice. If the swap fails,
  a notice offers Reload instead.

### Changed
- **Tickets retired into the Garden.** Every `attn ticket` write verb
  now prints the garden command that replaced it and exits nonzero, so
  an agent on stale guidance is told where the capability went. The
  app's ticket surfaces are garden surfaces: Cmd+Shift+T opens the
  garden fullscreen.

- **The garden is one space.** Seeds no longer belong to a workspace;
  plots are how work is grouped. The dock panel and fullscreen are one
  box — Cmd+Shift+T promotes and returns it, carrying your drill depth
  and scroll position. The panel decides between stack and columns from
  its width. The board uses semantic colors: ready is green, growing is
  blue, parked is quiet slate.

- **Delegation lineage is visible by construction.** A delegation
  launched from a session reporting to a seed nests its new seed under
  the caller's. Dispatching at a seed makes the delegate its tender,
  and taking a seed somebody else holds now needs `--confirm` on every
  verb.

- **Auto mode's environment is a list of slots**, not a paragraph. The
  classifier asks questions — is this domain trusted, what counts as
  production — and slots can answer where prose could not. Auto mode
  ships with no classifier model, and stays off until you name one.

- **Claude sessions launched by attn no longer carry Claude Code's own
  cross-session messaging tools** — they offered a second address book
  naming sessions by working directory. `attn agent list` and
  `attn agent msg` remain the way across, reaching codex sessions too.
  SendMessage stays, since it is how an orchestrating session continues
  its own subagents.

- **Streaming terminal output reuses GPU-ready vertex buffers** between
  paints, rebuilds only dirty rows in large redraws, and caps sustained
  output at 30 paints per second while keeping immediate interaction
  paints.

- **The agent pane header is always shown** and carries the session's
  name in sentence case beside its state dot.

- **Typing and pointer movement pause the settling countdown.** Any key
  you send freezes it; five quiet seconds release it. Moving the
  pointer pauses it the same way. Cmd+. still keeps the turn for good.

- **Session summaries and journal narration can each be switched off
  independently** in Settings.

- **Annotation labels are about what the agent said**, not the work.
  New: 👍 "I agree", "This is wrong", "I don't love this", "Show the
  receipt", "Cut this", "Simplify this", "Your call", "Ask me first".
  Agreement, disagreement, and clarification are one-click marks in
  both the terminal and the markdown reader. Most labels stop carrying
  a paragraph to the agent — the label alone is the message.

- **Markdown reviews keep the document wide** with floating notes,
  balance open documents against agent panes, and offer a tabbed Focus
  view.

- **A shell you split out of an agent is now that agent's satellite:**
  it gets no row of its own in the queue. Closing the agent or moving
  the shell gives it its row back.

- **The home screen says three things more honestly.** Snoozed agents
  collect in their own section. Pull requests split into yours and
  review requests. The keyboard hints row is gone; Cmd+/ opens the
  full shortcut list.

- **Settings is grouped by what you are trying to do** rather than by
  which subsystem the code talks to, and settings apply as you change
  them with a quiet "Saved" beside the field.

- **Seed tiles navigate plots** without opening new tiles, show the
  containing plot in the header, and keep the seed log behind a quiet
  disclosure.

- **The daemon's WebSocket port now requires a credential.** The app,
  CLI, and harness all read the same token file. Nothing to set up.

- **A parked runtime raises a critical notification**, so it gets the
  ambient sidebar strip instead of sitting quietly in the feed.

- **A crew member is written as a name** — Trellis in the sidebar, in
  `attn crew list`, on the session — everywhere you read one. Waking
  now takes two clicks: the first arms the row, the second wakes.

- **`attn app rollback` walks serving history** one step at a time;
  applying a version starts the history again from there.

- **The app SDK is a real package** apps import as
  `@victorarias/attn-app`.

- **113 shipped and abandoned plan docs removed** from `docs/plans/`.

### Fixed
- **A computer crash no longer deletes sessions attn could have brought
  back.** Recovery now keeps any session whose conversation is on disk
  and there is a launch intent to relaunch from, whatever agent it is.

- **Restarting the daemon no longer resets every running agent to
  "launching."** The state attn last concluded now stands, and the
  evidence behind it is recovered: the worker reports its latest title
  heartbeat, so the resolver can confirm or correct state on its first
  tick. A snoozed agent now actually comes back after a restart.

- **A Claude session running a long tool call no longer goes grey.**
  attn reads whether an agent is running from the title's shape rather
  than a list of spinner glyphs, so a spinner Claude has not shipped
  yet still reads as running.

- **Terminal scrolling no longer freezes the window.** Every wheel
  event painted the pane synchronously and reassembled every visible
  cell up to seven times over; the paint now happens once per frame.
  Scrolling also no longer gets stuck after wrapped output, where a
  stale read from the terminal model told attn the running program
  wanted the wheel events.

- **Codex output no longer crashes the browser terminal** after
  scrollback reflow exposes hyperlink-heavy rows. The app and daemon
  now build the terminal core from one shared source pin.

- **The terminal no longer freezes on resize** sequences following
  hyperlink-heavy output. The vendored engine pin moves off the
  mid-PR commit that introduced the loop.

- **Terminal arrow keys work again.** Keyboard input now talks directly
  to the pinned libghostty engine.

- **Cell colors are preserved in scrollback.** Lines that scrolled off
  the screen used to lose their foreground and background.

- **The standard 256-color palette is preserved** when applying attn's
  custom ANSI colors, so shell prompts on dark backgrounds are not
  rendered black.

- **Agents that ask the terminal whether it is light or dark now get an
  answer.** pi styled itself from a guess instead of from the theme in
  front of it.

- **Links stay highlighted and clickable while an agent is streaming
  output** elsewhere in the terminal.

- **Sessions started before an update that moved the terminal engine
  now reopen normally** instead of looping behind an error banner.

- **A session's screen no longer picks up a stray extra character**
  when a program is cut off partway through writing a non-ASCII
  character and the shell draws its next prompt immediately after.

- **A hidden session no longer holds GPU memory to draw itself.** Eight
  open sessions used to pay for eight windows; now they pay for one.
  Closed dock panels also release their GPU layers — about 110 MB less
  at rest. Terminal panes stop reserving an unused depth buffer.

- **The dashboard header no longer animates its gradient.** It painted
  every frame for as long as attn was open, including behind other
  views; idle CPU dropped from 14.0% to 2.1%.

- **A malformed tail in restored terminal history keeps the usable
  screen** instead of looping the reload warning.

- **Agent delivery is confirmed.** `attn agent msg` now says delivered
  only once the target actually picked it up; a session with something
  blocking its prompt has the message queued and says so.

- **When one app breaks the shared runtime, attn blames the right
  app** instead of whoever was waiting. A handler that blocks without
  yielding is charged to the app whose handler was running, and an
  uncaught error charges the app that started it.

- **A parked app runtime stays parked** — delivering an event no longer
  restarts one attn gave up on. The decision also survives a daemon
  restart.

- **`attn app rollback` with no version now returns to the version that
  was serving**, not the version id below. `attn app status` lists the
  recent version ids so you can name one.

- **App reconciliation is durable at the event-bus boundary.** An app
  receives no later fact until its owed rebuild completes. Disabled
  apps retain their unread facts and resume from their frozen cursor.

- **Apps now run on remote endpoints.** Setting up a remote machine
  installs the runtime host beside the binary. A remote endpoint that
  had stopped also recovers on slow connections — the daemon is started
  before the runtime is sent.

- **The daemon refuses to start when something else holds its WebSocket
  port**, naming the address, profile, likely owner, and way out.
  Workspace registration errors now fail immediately with the reason
  instead of timing out.

- **A window the daemon disconnects for falling behind now finds out**
  — a toast names what happened, instead of a silent reconnect. A
  request too large for the unix socket also gets an error naming the
  limit.

- **An eviction notice can no longer be lost to a hello in flight.**

- **A context-window cap now holds** even when `~/.claude/settings.json`
  sets its own value.

- **A running session no longer renames itself once a second.** The
  reason behind a state was re-evaluated on every title-frame sample,
  generating a durable event each time.

- **Auto-settle now waits for stop-time classification** before closing
  a turn.

- **Auto mode's denials are no longer lost** when the session cannot
  reach attn. Every refused call is written locally before anything
  is told about it.

- **A crew member no longer loses its name** to the auto-titler.
  Heartbeats can keep a member warm while it is waiting on the user
  without treating the heartbeat as the user's answer. Crew members
  wake on the model chosen for them, can be asked to sleep from the
  CLI or sidebar, and address the user in their guidance instead of
  naming attn's maintainer.

- **A delegation the chief starts now attaches to the role**, so
  handing it to another agent hands over the notifications.

- **An agent that dies and comes back can report on its ticket again.**
  attn's own notes about a death no longer block the write.

- **Pi session state now survives daemon restarts** and `/reload`
  without going stale. A pi session also shows as waiting on you while
  auto mode's breaker asks whether to keep going.

- **Extensions in a nisse conversation now hear pi's
  `session_shutdown`** when the session stops cleanly.

- **Closed tickets now remain in the archive forever.** A one-time
  upgrade recovers terminal tickets from backups and transcripts, then
  represents them as seeds. Work whose session died before the garden
  arrived is replanted as seeds.

- **`attn delegate` requires an explicit model** and defaults to medium
  effort. A workspace places the pane without choosing the checkout the
  agent edits. A flag-free delegate from a non-repo directory refuses
  instead of launching with no checkout.

- **Review-request automations continue their existing reviewer** when
  a still-requested PR receives new commits. New automations leave
  existing outstanding review requests alone.

- **A Codex session follows /new correctly** — updating its resume
  target, transcript, and dashboard activity together. Codex transcript
  bindings are persisted with the native conversation ID.

- **Ticket nudges arrive promptly** after a quiet period instead of
  making observers wait up to 30 minutes. A doorbell typed into a
  shell session lands every time.

- **The conversation slice counts only origin-stamped turns as human**,
  so session titles and ticket classification describe the work instead
  of the slash-command boilerplate.

- **A connected plugin whose health is not moving no longer wakes the
  rest of attn** — 5,760 events a day while idle, each re-scanning
  both plugin directories from disk.

- **The garden panel lists what you are looking at.** A seed inside a
  crown shows only in its plot, closed seeds hide behind a counted
  toggle, the font size setting sticks across restarts, and the
  selected row is visible on any display.

- **Large Mermaid diagrams keep readable labels** inside a scrollable
  viewport and open in a focused view with zoom controls.

- **`attn profile clean` now reaps conversation hosts, plugin runtimes,
  and pty-workers** before removing data, and also removes the app's
  local data dir. Named-profile windows identify themselves at a
  glance, and a profile can no longer act on another profile's data.

- **Document queries return answers from one transaction**, so a write
  landing mid-read cannot silently empty a page. Timestamps sort
  correctly everywhere — documents, background work, turns, cursors,
  and listings.

- **Writes stop losing races** they should have waited out: every store
  transaction now takes the write lock when it begins.

- **The annotation editor no longer opens where you cannot use it.** It
  places itself inside the pane, steps off the panel when it would land
  underneath, and follows resizes. The quick-label picker measures
  itself before deciding where to open. Agent commentary is annotatable
  as soon as it appears. Completed answers remain annotatable across
  rendered links. A comment editor keeps its text when you click
  elsewhere.

- **A busy board no longer blanks the window.** Zoom mode is kept in
  one place, so rapid session updates cannot loop the renderer.

- **Snoozed agents wake after system sleep.** Background work scheduled
  on an exact second starts on that second.

- **`make install-daemon` signs the binary again on macOS.**

- **Fresh clones build the bundled plugins**, and released builds carry
  them.

- **Typing in a settings field is no longer wiped** when some unrelated
  setting changes underneath you.

- **A long conversation now says when history has been dropped** instead
  of appearing to begin mid-thought.

- **`attn daemon stop` works on Linux without lsof.** The app can also
  replace a stale daemon on Linux.

- **A workspace header click selects the first session** shown in that
  workspace, not the first one that arrived.

- **A periodic tick whose record the database refused is retried**
  instead of being lost until the next daemon restart.

- **Workspace tile collapse stays stable after a resize.**

### Removed
- **attn no longer supports OpenCode.** The bundled driver plugin is
  gone. Existing OpenCode conversations stay in their own tool.

<!-- changelog-fragments-sha256: a066d89c9fef05a8bc26acb70afad3a9f9c605ccceaa45ee4b3e5df31ad74586 -->

---

## [2026-08-02]

### Added
- **Opt-in local model-training capture.** Settings > Data can now record the
  exact visible text from local Codex and Claude terminal viewports into private,
  profile-local hourly JSONL files. Capture is off by default, reacts promptly
  to daemon state changes, deduplicates unchanged viewports, and has configurable
  sampling and oldest-first storage limits. Disabling it stops new writes without
  deleting the corpus already collected.
- **Terminal panes now show what they are doing.** A shell pane used to sit at
  a grey idle dot forever; now it reads the terminal's foreground directly, so
  it shows working while a command runs and returns to idle when the prompt
  comes back. A long build in a terminal pane is finally visible from the
  dashboard and the workspace roll-up. Shell panes still never enter the
  attention queue.
- **Command blocks and instant state edges in zsh and bash panes.** Terminal
  panes now inject shell integration for zsh and bash, so both emit the same
  prompt/command marks fish always has: commands become selectable blocks in
  the terminal, and state transitions are instant and carry the command line
  and exit code instead of waiting on the once-a-second foreground check. An
  ssh session to a host whose shell emits the marks reports its remote prompt
  and commands the same way. Set `ATTN_NO_SHELL_INTEGRATION=1` to opt out.

### Fixed
- **Interrupting an agent settles its session right away.** Hitting ESC to halt
  claude, codex, or copilot mid-turn used to leave the session showing *working*
  for a full minute, then briefly *idle*, then *unknown* — because none of them
  fires any hook when a turn is interrupted, so nothing ever closed the turn.
  attn now reads the halt out of the agent's own transcript and settles the
  session to *idle* within a second or two, with `turn_aborted` as the reason in
  `attn state explain`. A halted copilot session was the worst of the three: it
  writes no turn-end event either, so the session stayed green for the rest of
  its life.
- **Copilot sessions launched through a symlinked directory no longer sit at
  *launching* forever.** Copilot records the directory it resolved rather than the
  one it was given, so a session started under a symlinked path — `/tmp` on macOS,
  for instance — was never matched to its own transcript, and copilot's live state
  comes from that transcript.
- **A halted turn is only ever your own.** Quoting or pasting claude's
  `[Request interrupted by user]` marker into a prompt no longer settles the
  session you are talking to, a turn codex or copilot ended for its own reasons is
  no longer read as you halting it, and a session that resumes onto a transcript
  with older halts in it no longer settles on one of them. A copilot turn that
  copilot itself abandoned still ends the turn — it just ends it without putting a
  halt you never made in your history.
- **A session waiting on its own background task no longer goes grey — or rings
  you — a minute in.** When a Claude turn yields with a background process still
  running ("the build is running; I'll continue when it completes"), attn now
  asks its stop-time judge to read the ending with that fact in view. A turn
  that is waiting on its own work stays green for as long as the wait takes,
  instead of flipping to idle after 60 seconds and putting a false turn in your
  queue. The judgment cuts the other way too: a turn that finished but left
  something running (a dev server, a watcher) settles into your queue instead of
  staying green forever. When no judgment lands, the previous 60-second
  behaviour remains as the fallback.

---

## [2026-08-01]

### Added
- **Automatic session titles from your first conversation.** When a new session
  finishes its first exchange, attn generates a descriptive title from what you
  discussed and replaces the default folder-name label. Manual renames always
  win — any session you've renamed stays that way.

### Changed
- **Queue rows give the whole line to the session name.** Sidebar rows in the
  agent queue no longer show the workspace name, the waiting time sits at the
  right edge, and the settle/pin/actions buttons appear over the right edge on
  hover instead of permanently reserving space — so long session names are
  readable instead of truncating next to empty space. The pin button's tooltip
  still names the workspace a row would leave the queue by.

### Fixed
- **⌘J jumps to the agent that has waited longest.** Jump-to-waiting used to
  pick the first waiting session in sidebar workspace order, which made its
  target feel arbitrary. It now follows the queue's own order — the turn owed
  longest, the same row the "Your turn" band lists first.
- **Codex sessions no longer mistake attn's own bookkeeping for their
  conversation.** attn's stop-time classifier runs a small codex call from the
  session's directory, and its saved log could be picked up as the session's
  transcript — so state classification, session digests in the Notebook, and
  orphaned-ticket reconciliation could read an internal `{"verdict":...}` note
  instead of what the agent actually said. Transcripts now resolve by the codex
  session's own id, the classifier no longer saves a log at all, and headless
  codex runs are excluded from transcript discovery.
- **A turn that closes on its own hands you the next agent.** Auto-settle closes
  a turn on a timer, and settling from a sidebar row goes straight to the
  daemon — neither moved you on, so the countdown finishing on the agent you were
  watching dropped its row from the queue and left you sitting on an agent that
  was done with you. Closing a turn now hands over the next agent that owes one
  (or takes you home when none does) however that turn closed, not just when you
  pressed ⌘⇧E. A turn closing on an agent you are not looking at still leaves
  your selection alone, and pinning a workspace still keeps you where you are.
- **A workspace that holds only a tile can be closed again.** Closing the last
  notebook, markdown, or browser tile in a workspace with no agents left the
  workspace in the sidebar — and every later click on its × did nothing, so the
  row could never be dismissed. Closing that last tile now closes the workspace
  with it. Workspaces stranded by the old behaviour are cleaned up the next time
  the app starts.

---

## [2026-07-31]

### Changed
- **Delegated worktrees always start from the repository default branch.** Every
  `attn delegate` placement now uses `origin/<default>`, or the local default
  branch when no matching remote exists, instead of inheriting the branch checked
  out in its source directory. Use `--from <ref>` to deliberately continue or
  stack on in-progress work.

### Added
- **Delegate an existing ticket without duplicating it.** `attn delegate
  --ticket <id>` now starts an agent from that ticket's
  description, preserving its activity thread instead of creating a duplicate;
  orphaned tickets transfer automatically while active takeovers require
  `--confirm`.

---

## [2026-07-29]

### Added
- **Settling the last turn takes you home, and home tells you everything is
  settled.** Working down the agent queue used to end nowhere: settling the last
  agent that owed you a turn left you sitting on that same agent. It now lands
  you on the home screen, which leads with an "All settled" banner and a line
  saying what is still running — three working, one scheduled, or nothing at
  all. Nothing owes you a turn and nothing jumps in on its own; the next turn
  waits in the queue until you go and take it.
- **Auto-settle: turns you have already dealt with can close themselves.** Off by
  default; turn it on in Settings > General, or from ⌘K. When a session that owes
  you a turn goes back to work — which is what happens after you steer an agent —
  attn waits 30 seconds, then runs a 15-second countdown and settles the turn for
  you. Settling this way is identical to pressing ⌘⇧E yourself, and it never
  changes which session you have selected.
- **The countdown is visible wherever the session is.** Its terminal tile grows a
  "Settling…" chip with a draining bar; a session with no tile on screen shows a
  violet bar on its sidebar row instead, so a turn is never closed silently. The
  bar drains right-to-left in violet against the nudge countdown's left-to-right
  sky blue, so the two never read as the same event.
- **⌘. keeps the turn.** Press it, or click the chip, and the countdown stops and
  the turn stays yours. It will not re-arm while the agent keeps working; steering
  the agent again starts a fresh one. Anything that takes the session out of
  `working` cancels the countdown too.
- **Both delays are configurable.** Settings > General takes the wait before the
  countdown starts (5–3600s) and the countdown's own length (3–600s)
  independently.

### Changed
- **Creating a worktree is the first thing the repo chooser offers.** After
  picking a repository, the new-worktree form now sits at the top of the
  chooser, already expanded, with a generated name such as `frosty-newt`
  pre-filled and "start from origin/&lt;default branch&gt;" preselected — so a fresh
  worktree off the latest upstream costs a single Enter. The name is selected on
  arrival, so typing replaces it, and the ⟳ button (or ⌃R) draws another one.
  Existing worktrees moved below the form under "Open existing"; ↓ steps into
  that list, where Enter, D, R, and the number shortcuts behave as before.
  Choosing a path that resolves to a specific worktree still lands on that
  worktree, so Enter opens it rather than creating something new.
- **Every delegation is now tracked as a ticket.** Delegating from any session —
  not just the chief of staff — opens a ticket bound to the new agent, with the
  brief as its description, and tells that agent to report its work state onto
  it. The ticket reaches the session that delegated it, the delegated agent, and
  the chief of staff, so a delegation you started shows up on your board, you can
  send the agent a note with `attn ticket comment <ticket-id>`, and the chief
  keeps its overview of every delegation in the system. Previously only the
  chief's delegations were tracked and every other one was invisible and
  unreachable. Delegating into a hidden workspace still unmutes it only for the
  chief, and only the chief's own delegations are marked as delegated-from-chief
  in the sidebar.
- **Home is a place in the app, not a screen that replaces it.** The home screen
  now sits beside the sidebar exactly as an agent's terminal does, so you can see
  the queue and the workspace tree while you are on it. Grid view still fills the
  window.
- **The sidebar has a Home row.** It sits at the very top, above the chief of
  staff and "Your turn", and highlights while you are on the home screen. It
  shows the shortcut home is actually bound to (⌘⇧H), and the collapsed sidebar
  keeps its home button. The "WORKSPACES" heading and the ⌘G hint it carried are
  gone — that hint had been stale since grid view took ⌘G.
- **The home screen understands turns.** With the agent queue on, it leads with
  the turns you owe, oldest first with the age of each, and files everything else
  under *Settled*, still grouped by what it is doing. Previously it grouped
  purely by state, so agents you had already settled kept being announced as
  waiting for you. With the queue off it is unchanged.

---

## [2026-07-28]

### Fixed
- **Queue rows can be opened from the keyboard.** Each row in the agent queue
  now offers a real, focusable control for opening its agent, with a visible
  focus ring and a name screen readers announce. Previously the row responded
  only to a mouse click. Clicking anywhere on the row still opens it, and the
  settle, pin, and actions buttons are unchanged.

### Changed
- **Settling a turn hands you the next agent that owes one.** ⌘⇧E now settles the
  selected agent and selects the next turn in queue order — oldest owed first,
  wrapping to the top — so working through the queue no longer takes two
  keystrokes per agent. With nothing left to go to, the selection stays where it
  is. The shortcut is still bound only while the queue arrangement is on, and a
  row's own settle button still settles just that row without moving you.
- **The agent queue is switched on from the sidebar itself.** The toggle moved
  out of Settings into the sidebar's display popover — the slider icon beside the
  "+" in the Workspaces header — where it sits above Display, Tile focus, and
  Tile-only workspaces. ⌘K still turns it on and off and always agrees with the
  switch.
- **Delegated Git work starts isolated by default.** `attn delegate` now creates
  a new worktree automatically when its target is in a Git repository, including
  for read-only and discussion work. Use `--no-worktree` to deliberately continue
  in the resolved checkout; explicit branch, base, repository, and path options
  still customize the new worktree.
- **Choose how the focused workspace tile is shown.** Sidebar display settings
  now offer dimming alone, an edge rail, or a depth spotlight for the selected
  terminal, markdown file, browser, or other tile, and remember the choice across
  launches. The selected tile stays fully opaque while every unselected tile is
  dimmed to the same level in all three modes. Spotlight depth and corner marks
  are static so they do not keep consuming animation work.

---

## [2026-07-27]

### Added
- **The agent queue: a list of the turns you owe, at the top of the sidebar.**
  Off by default; turn it on in Settings > General, or from ⌘K. An agent joins
  the queue when it wants you — waiting for input, waiting for approval, or in a
  state attn cannot explain — and the queue is ordered by how long you have owed
  it, oldest first, across every workspace. The chief of staff sits in its own
  slot above the list rather than competing with the work it dispatched. An agent
  that owes you nothing is still right there below, under *Settled*.
- **Settle (⌘⇧E) is how a turn ends, and the only way it ends.** Prompting an
  agent does not take it off your list — you sent it back to work, and only you
  know whether that finished what you owed it. Settling an agent that is still
  running is the ordinary move: it means "done with this for now", and the agent
  comes back the next time it wants you. Everything you have not settled is still
  there after a restart.

### Changed
- **The focused pane or tile is now marked, not just brightened.** The focused
  leaf carries an accent ring and an accented header, applied the same way to
  terminals and docked tiles, so which one has the keyboard is readable at a
  glance.
- **An agent that finishes its run joins the queue too.** A run you asked for
  that ended without a question is still a result nobody has read, so it lands at
  the bottom of the list. So does an agent you just launched and have not spoken
  to yet: nothing will happen in it until you type, which makes it a turn you owe
  like any other.

- **The sidebar in queue mode is now the whole standing order.** *Your turn* is
  followed by *Settled*, and an agent is drawn in exactly one of them — one row
  per agent, no workspace groups. Previously the band sat on top of the unchanged
  workspace tree, so every queued agent appeared twice and looked like it moved
  when only one of its two copies did. Settling now moves an agent to *Settled*
  rather than back into a group. Pinned workspaces keep their groups below, which
  is where a pinned agent lives instead of the queue; muted workspaces are
  unchanged. Turning the queue off restores the full tree exactly as before.
- **Pin and mute a workspace from anywhere.** Every queue row has a pin button
  that takes its workspace out of the queue, and ⌘K can pin or mute the workspace
  of the agent you are in. Pinning used to be reachable only from a workspace
  group header, which queue mode no longer draws. The per-session menu — chief of
  staff, close, reload — is on the queue rows for the same reason.

### Fixed
- **The focus ring around a terminal pane is whole again.** On an agent or shell
  pane the accent ring flashed on open and then collapsed to a single line above
  the header, because the terminal's own background painted over it. The ring
  now draws over pane content — including a bound ticket's detail overlay — so a
  focused terminal is outlined on all four sides exactly like a focused markdown
  tile, whatever the pane is showing.
- **A docked markdown file can now be focused like any terminal pane.** Focus in
  a workspace used to belong to terminals only, so a markdown or notebook tile —
  the surface an agent opens when it shows you a file — could never be the
  focused thing. Clicking it did nothing you could see, ⌘W acted on whichever
  terminal was focused before, ⌘⌥arrows skipped over it, ⌘⇧Enter could not
  zoom it, and ⌘Enter (send annotations) only worked if focus had happened to
  land inside. Docked tiles are now first-class focus targets: click one, or
  navigate into it with ⌘⌥arrows, and it becomes the focused leaf — ⌘W closes
  that tile, ⌘⇧Enter zooms it, and the annotation shortcut is armed.
- **A settled agent no longer comes straight back while it is compacting.** A
  Claude session running `/compact` repaints its terminal title more slowly than
  it does mid-turn, and attn read each of those pauses as the turn ending: the
  session flickered between green and settled once a second, and every one of
  those flickers put it back in the queue a second after you settled it. attn now
  waits for the title to stay quiet before calling a turn over, so a pause in the
  repaint is no longer mistaken for the end of the work.
- **An agent that ran a background task no longer turns purple while waiting for
  you.** Anything left running in the background — a build, a watcher, a
  background shell — kept its agent green after the turn ended, and once that
  green ran out of evidence the agent went to *unknown* instead of asking for
  you. It happened to every agent that used a background task, and the agent
  stayed purple until it next did some work. Claude announces when it is sitting
  at its prompt waiting for input, and attn now believes that over an
  unfinished background task, so the agent joins your queue as what it is.
- **A scheduled wakeup no longer hides an agent from you.** A session parked on a
  cron or a `/loop` was drawn as *scheduled* no matter how its turn actually
  ended — attn never even looked at how it ended — so a question it asked on the
  way to its next run never reached your queue, and the same session turned
  purple a minute and a half later, as though being quiet between runs were a
  fault. A wakeup on the calendar says nothing about whether the agent needs you,
  so it no longer decides anything: an agent that stopped to ask you something is
  drawn as waiting for you, and one that simply finished joins your queue like
  any other agent with a result nobody has read. If you want a loop to run
  without ever being asked about it, pin its workspace — that has always kept a
  workspace out of the queue, and it says what you mean instead of being inferred
  from a schedule.
- **An agent stopped by a rate limit or a billing problem now asks for you.**
  When Claude's API cuts a turn short, the agent produces nothing and cannot
  continue until you act. It used to be indistinguishable from an agent that
  finished and went quiet, so it sat there looking done. It now joins your queue,
  and the reason — rate limit, expired login, unpaid bill — is on the session.
- **Compacting no longer flickers an agent between working and finished.** An
  agent rewriting its context does so silently for half a minute, which read as a
  finished turn; the agent dropped into your queue and pulled itself back out a
  moment later. Claude reports when compaction starts and ends, and attn now
  waits it out.
- **A background subagent's work no longer clears an approval you have not
  answered.** Anything an agent ran in the background reported its progress as
  the main conversation's, so a tool finishing back there wiped out the
  permission prompt sitting in front of you and drew the agent as busy.

### Removed
- **The long-run review gate is gone.** Runs over five minutes used to hold their
  final color back until you looked at the session. A finished run now publishes
  what it actually is straight away, and the queue is what carries it to you.

---

## [2026-07-26]

### Fixed
- **Sending markdown annotations to a Claude session now actually submits.** The
  feedback landed in Claude's composer and sat there unsent until you pressed
  Enter yourself. Claude folds an Enter that arrives together with a paste into
  the pasted text, and attn was sending both at once. Enter now follows the paste
  as its own keypress. Same fix for the ticket nudge, the notebook inbox
  doorbell, and the Present review notice, which are delivered the same way.

### Added
- **`attn state explain <session>` (`--json`)** replays a session's recent state
  observations and shows which rule produced the color it is showing, and why.
  Intermittent color bugs previously had no evidence trail at all.

### Changed
- **Session colors are now decided from what the agent says about itself, not
  from reading its screen.** Claude Code and Codex both broadcast what they are
  doing — a spinner glyph in the terminal title, repainted about once a second,
  plus hooks that bracket a turn and announce permission requests — and attn now
  resolves a session's state from that evidence instead of pattern-matching the
  rendered TUI. Screen scraping produced the failures this replaces: a session
  stuck yellow after an approval was granted, a session left green after it had
  stopped, and prose in the terminal inventing an approval request that was never
  made. One ordered set of rules decides every color, so a state can no longer
  depend on which subsystem wrote last. Copilot, which has no such signals yet,
  keeps the old screen reading.
- **Unattended runs no longer flash yellow on every tool call.** When a guardian
  is answering permission prompts on your behalf, an approval is only shown if it
  is still unanswered a minute later — long past the guardian's real response time
  (measured in milliseconds for Claude, low seconds for Codex), so a genuine
  request you need to see still surfaces while the automated round trip stays
  invisible. With no guardian in the loop there is no delay at all.
- **A session whose signals are lost now recovers instead of freezing.** If a
  hook goes missing, the turn settles on its own once the agent has been quiet
  long enough to be sure, and a session that has gone completely silent for 90
  seconds is reported as stuck rather than left showing a color nobody should
  trust. Previously a single lost hook could strand a session in the wrong state
  for the rest of its life.
- **A finished result you have not looked at stops counting as fresh after ten
  minutes.** The session is still idle — the state does not change — but work you
  asked for is no longer quietly indistinguishable from work you have already
  read.
- **Codex sessions settle about twice as fast.** Their stop-time classification
  now runs on the cheapest model of the current family, measured end to end at
  3.9s against the previous path's 9.3s. The session holds its pre-settle color
  until that verdict lands, so the latency was visible.
- **Stop-time classification for Claude sessions now runs through the same
  isolated headless path as attn's other background Claude runs**, instead of a
  separate Go SDK wrapper. The judgment call is unchanged (same prompt, same
  Haiku default, same `ATTN_CLAUDE_CLASSIFIER_MODEL` override, same
  waiting/done verdict), but the run is now hermetic: no MCP servers attach, the
  user's Claude settings and slash commands are not loaded, tools are disabled,
  and the environment is scrubbed. Previously the classifier inherited ambient
  Claude configuration, so a slow or needs-auth MCP connector could delay or sink
  a classification and leave a session's state `unknown`.

## [2026-07-25]

### Added
- **Claude's (and Codex's) default model and reasoning effort are now
  configurable for every session, not just chief-of-staff launches.** New
  Settings > Agents controls ("Default model & effort") set
  `default_model_<agent>`/`default_effort_<agent>`, applied to every launch
  of that agent (chief or not) via `--model`/`--effort`. Previously only a
  chief-of-staff launch could pin a model/effort
  (`chief_model_<agent>`/`chief_effort_<agent>`); a regular session always
  fell through to the agent's own hardcoded default with no way to change
  it. Precedence is unchanged and additive: an explicit per-spawn pin (e.g. a
  delegation's `--model`) still wins outright, a chief launch still prefers
  its `chief_model_<agent>`/`chief_effort_<agent>` override, and only then
  does the new default setting apply; leaving both blank keeps today's
  behavior (the agent's own default).

### Changed
- **Session restore is now deeper and more faithful.** Reopening or reconnecting
  to a running agent rebuilds the terminal from a full server-side snapshot of
  the session's screen and scrollback — truecolor, soft-wrapped lines, and
  alt-screen state included — instead of replaying a best-effort byte history.
  Restores are text-only: inline images (sixel/kitty) still render live but are
  not preserved across a restore.

## [2026-07-24]

### Added
- **⌘P opens a markdown file from anywhere in the app.** The palette starts on
  the files you opened most recently and, as you type, fuzzy-searches the
  markdown under the selected session's folder — no native file dialog, no file
  tree. Picking a file docks it as a reader tile bound to that session, exactly
  as ⌘+clicking a link does. A focused Editor tile keeps its own in-tile ⌘P.
  The search covers what git tracks plus untracked files, so ignored build
  output never crowds out your documents.
- **Type a path in ⌘P to browse the filesystem.** A query that starts with `/`,
  `~/`, or `./` lists that folder one level at a time — Enter on a folder goes
  into it, Enter on a file opens it — so documents outside the session's folder,
  or ones `.gitignore` hides from the search, are still a few keystrokes away.
  Ordinary queries like `docs/plan` keep searching as before.
- **⌘P offers markdown your agent just wrote.** A document Claude Code or Codex
  creates or edits shows up in the opener without you having opened it first, so
  the plan an agent produced mid-turn is one shortcut away instead of something
  you have to go find. Files you opened yourself still rank first, and files in
  the workspace you are looking at rank above ones from another project. Only
  markdown is tracked, and edits an agent makes through the shell rather than
  its edit tools are not counted.

### Changed
- **Dot-folders like `.claude` are now searchable in ⌘P.** Documents kept in
  dot-prefixed folders were listed when browsing by path but invisible to the
  search; both now show them. Git's own `.git` folder stays hidden.

### Fixed
- **Sessions interrupted by a daemon or machine restart now recover when their terminal pane opens.** attn preserves the session's launch settings, restarts the recoverable session using the pane's current terminal size, and reconnects it automatically instead of leaving a "Failed to attach PTY" message. Sessions that cannot safely be revived still show the normal attach error.

## [2026-07-23]

### Changed
- **Automations are now edited in a structured form instead of a YAML
  editor.** Pick a trigger (manual, scheduled, or PR review requested) and the
  form shows only the choices that matter for it, with a plain-words summary
  of what the automation will do. The ID is derived from the name as you type
  (customizable until the first save), schedules always use your machine's
  local time zone, and the model and effort pickers offer what each agent
  actually supports — including an "Agent default" choice. Mistakes are
  caught as you edit, a save that conflicts with a change made elsewhere
  offers a one-click Reload, and automations can now be deleted or
  enabled/disabled from the editor too.

## [2026-07-22]

### Fixed
- **Copilot mouse selection no longer remains stuck after releasing the
  button.** attn now respects Copilot's configured mouse mode, guarantees that
  a tracked press receives a matching release outside the terminal or on lost
  focus, and correctly reports passive pointer movement without pretending the
  left button is still held.
- **`attn pr wait-ready` no longer returns instantly on a stale review verdict
  while a re-review is pending.** When the reviewer has been re-requested, an
  approval or changes-requested verdict that was already present when the wait
  began is treated as stale context; the wait continues until the reviewer
  submits a new review. With no re-review pending, an existing verdict still
  returns immediately as before.
- **Terminal panes no longer get stuck narrower than their pane after closing a
  neighboring split.** Content now grows to fill the pane again; previously it
  could stay wrapped at the old, narrower width until an unrelated layout change
  triggered a redraw.
- Closing a shell pane now hangs the shell up promptly instead of stalling ~10 seconds and force-killing it; remote pane/session close reliably confirms worker teardown instead of timing out mid-kill.

### Changed
- **The automations CLI's `attn automation show` now prints the definition's
  YAML directly to stdout** instead of a JSON-wrapped blob, and `delete`,
  `validate`, and `cleanup` print small purpose-built summaries instead of raw
  store rows. The Automations panel's list badge (which run failed, and when)
  now loads with the rest of the list in one request instead of a separate
  fetch per definition, so opening the panel with many automations feels
  noticeably snappier.

## [2026-07-21]

### Fixed
- **New bash shell tiles no longer print a spurious "No such file or
  directory" for `.bashrc` before dropping to the prompt.** The PATH-restore
  overlay introduced for bash/sh login startup temporarily swaps `$HOME` to
  an ephemeral directory; bash caches the `~` home-directory lookup from
  that startup moment and doesn't notice the overlay resetting `$HOME` back
  to the real value, so the first `~` reference in the user's own startup
  files (commonly `source ~/.bashrc`) resolved against the now-deleted
  overlay directory instead. The overlay now forks one throwaway external
  command right after restoring `$HOME`, which flushes bash's stale cache
  before any of the user's real startup files run.

### Added
- **You can now write and edit automations in the app.** The Automations panel
  has New and Edit buttons that open the definition's YAML in an editor, so
  creating an automation no longer means dropping to a terminal. Validate
  checks a definition without storing anything and reports the first problem
  it finds; Save stores it. Three mistakes are refused rather than silently
  accepted: changing the `id` of a definition you are editing (which would
  leave the original running and quietly create a second one), creating a new
  automation whose `id` already belongs to one you have (which would replace
  it wholesale), and saving over a definition that changed elsewhere since you
  opened it — the last offers a reload. If the definition was *deleted* while
  you had it open, saving is refused rather than quietly bringing it back, so
  an automation you turned off does not start running again behind you.
  Your YAML is now stored as you wrote it, so comments and formatting survive
  an edit round-trip — including against someone else editing the same
  definition, since a comment-only change counts as a change; definitions
  applied before this release are rendered from their stored form the first
  time and keep their new text afterwards.
- **Automations now have a panel in the app.** A new toolbar button opens an
  Automations panel that lists every definition with its trigger and
  enabled state, lets you enable/disable or run a manual automation now,
  shows each definition's run history with failures called out inline, and
  jumps straight to the ticket or session a run produced. Changes made from
  the CLI (`attn automation apply`) appear in the panel immediately, and
  daemon rejections are shown in the panel rather than silently swallowed.
- **`attn automation validate --file <path>`** checks a definition without
  applying it, using the exact same checks `apply` runs.
- **Automations can now run on a schedule.** A definition can declare a cron
  schedule with a required time zone and fire an ordinary visible agent
  session at each intended instant — for example, a recurring merged-worktree
  cleanup. After daemon downtime, `catch_up: latest` runs the newest missed
  instant once, while `catch_up: skip` quietly drops instants older than a few
  minutes; a backlog never replays as a storm of runs. `continuity: singleton`
  keeps every occurrence on the same ticket and session instead of opening a
  new one each time.
- **pi sessions now report their own state and take steering in-band.** A pi
  session launched by attn loads a bundled companion extension that declares
  when the agent is working, tells attn how a turn ended — done, or waiting
  on your reply — and receives ticket nudges and doorbell wakes as real user
  messages steered into the conversation instead of keystrokes typed into
  the terminal. Forking or starting a new session inside pi keeps attn's
  resume token current.
- **Automations can now be retired and their worktrees reclaimed.** `attn
  automation delete <id>` retires a definition; its finished runs keep their
  tickets and history. `attn automation cleanup <id>` reclaims worktree disk
  space for a definition's finished runs on demand, reporting each one it
  skips rather than leaving it unmentioned: a worktree with uncommitted
  changes, and a worktree still in use by a live session or a live
  continuity thread, are both reported as kept, not silently dropped from the
  result. A background sweep now does the same automatically for old
  finished runs — keeping the newest 200 per definition, or anything younger
  than two weeks. A run whose session is still open, or whose continuity
  thread is still bound to it via a shared worktree, is never touched, so a
  recurring automation is never bricked by its own retention. Both of those
  hold the disk independently, and both have to lift before it comes back:
  the session has to end, and the thread's documenting ticket has to age out
  (see the ticket retention entry below). This release fixes the second one,
  which previously never lifted at all.
- **Closed tickets are now hard-deleted after 30 days.** A ticket closed as
  done, failed, or crashed is kept for 30 days in case you need to refer back
  to it, then permanently removed along with its activity, attachments, and
  events. Open tickets are never touched, however old.

### Changed
- **`catch_up` is now schedule-only.** Applying an automation whose manual or
  GitHub trigger carries a `catch_up` policy fails validation with a clear
  error; remove the field from the definition. Already-stored definitions are
  unaffected.
- **Later review requests return to a safe existing reviewer.** Per-PR
  automations now resume a stopped reviewer with its recorded transcript and
  pinned unattended policy, reopen archived tickets after successful delivery,
  and preserve reviewer changes in the owned worktree. Missing worktrees,
  unavailable transcripts, and changed pull-request heads fail visibly instead
  of silently starting in the wrong context.

### Fixed
- **Turning an automation off in the panel now sticks.** The enable/disable
  toggle and the `enabled:` line in a definition's YAML were tracked
  separately, so disabling an automation and then editing it — even just
  adding a comment — saved the old `enabled: true` back and started it running
  again, reported as an ordinary successful save. For a scheduled automation
  that meant unattended sessions firing after you had turned them off. The
  toggle now updates the definition itself, so the editor opens on the
  automation's real current state and a later edit cannot undo it. Your
  comments and formatting survive the toggle untouched.
- **Reverting an automation's prompt to an earlier version no longer
  permanently blocks new runs.** A→B→A edits used to refuse every future run
  once any earlier revision shared the same prompt/launch/location, even
  after that revision's own ticket was long gone. Continuity is now checked
  per prior run's own thread: a revert is refused only when it would reuse a
  thread whose own ticket vanished out from under it, not merely because some
  unrelated earlier thread's ticket is gone — including once that ticket has
  aged out via the ticket retention sweep above.

## [2026-07-19]

### Added
- **pi can run as an attn session.** The new bundled `attn-pi` plugin drives
  the pi coding agent: create pi sessions with an optional initial prompt,
  pin the model and thinking effort, and resume a past session with its pins
  re-applied. Enable it with `attn plugin install-bundled attn-pi`. Requires
  pi 0.80.10 or newer; resuming refuses to run on an older pi version than
  the session last used.
- **Waiting on a pull request returns as soon as something needs you.** `attn pr
  wait-ready` watches checks, reviews, and comments in one request and stops at
  the first actionable update: a failing check, a review requesting changes, a
  new comment from a person, or approval on a green exact head. Each outcome has
  its own exit code, with `--json` for the full detail. Comments from bots are
  ignored, as are comments already on the pull request when the wait begins.
- **Requested GitHub reviews can prepare a local reviewer automatically.** An
  enabled `github_review_requested` automation consumes attn's existing PR
  refresh, pins the requested PR's exact head, and creates one durable
  chief-owned ticket and steerable reviewer session. Repository filters,
  restart-safe latest catch-up, review-request cycle deduplication, and
  per-PR coalescing prevent polling or concurrent refreshes from launching a
  duplicate reviewer; the automation never posts or changes anything on GitHub.
- **Live agent transcripts are inspectable from the CLI.** `attn session
  transcript <session-id>` prints timestamped conversation, tool, and error
  events across supported agents, with `--follow` for live updates and opaque
  cursors for safe resumption. Provider-specific records stay behind the daemon
  boundary, and secrets are redacted before output.
- **Environment failures can be diagnosed before a run starts.** `attn
  preflight` checks required tools and writable paths, verifies the active
  profile's app, daemon, socket, routing, and protocol versions, and reports the
  selected agent model and effort without changing the environment.

### Fixed
- **Delegated worktrees no longer land in an unrelated repository.** When `attn
  delegate --workspace <id> --worktree <branch>` ran without `--repo`, it chose
  the repository from the workspace's recorded directory — a value that is
  rewritten every time the workspace is registered and never updated when its
  sessions move, so it could name a repository the workspace had nothing to do
  with. The repository now comes from the sessions already in that workspace,
  and a workspace whose sessions span several repositories asks for `--repo`
  instead of silently picking one. Delegating into an existing workspace now
  starts the branch from the repository's default branch — `origin/<default>`
  when it exists, so the work begins from what upstream has. Those sessions may
  sit in several worktrees of one repository, so starting from whichever one the
  daemon happened to list first was arbitrary, and starting from whatever the
  main checkout had checked out was just as incidental. Pass `--from` to start
  elsewhere.
- **Retried delegations no longer create duplicate agents or tickets.** `attn
  delegate` now prints a durable request and operation identity before slow
  worktree preparation, shows concise progress while it waits, and lets callers
  retry or inspect an unknown outcome by that identity. Concurrent retries
  converge on the same session, interrupted preparation resumes after a daemon
  restart, terminal failures stay terminal, and sharing an active worktree now
  requires the explicit `--allow-worktree-reuse` override.

## [2026-07-18]

### Fixed
- **`attn daemon stop` now actually stops the daemon.** Previously the
  subcommand didn't exist: running it would try to *start* a daemon instead —
  silently launching one in the foreground if none was running, or erroring
  "daemon already running" if one was. It now stops the current profile's
  daemon, matching the guidance `attn db restore` gives. Unknown `attn daemon`
  subcommands now fail with an error instead of starting a daemon.
- **Orphaned session workers now clean themselves up.** A per-session PTY worker
  whose daemon is gone for good (e.g. a torn-down test profile, or a daemon that
  was killed and never restarted) previously kept running forever, accumulating
  stray `attn pty-worker` and agent processes. Workers now stop themselves after
  12 hours with no daemon attached and no terminal output, ending their agent
  process and removing their registry/socket files. Daemon restarts and upgrades
  are unaffected — a reattaching daemon cancels the countdown, and a busy agent
  producing output defers it.

### Added
- **Manual PR-review automations now work from an exact isolated checkout.** Run
  a repository-worktree definition with `attn automation run <id> --pr-url
  <url>` to resolve the current PR head through a read-only GitHub request and
  launch the local reviewer in a detached per-session worktree. Definitions can
  use a profile-managed repository cache or explicit validated local-clone
  overrides; the run records the source, main repository, worktree, and pinned
  revision without posting or changing anything on GitHub.
- **CLI-driven automations can prepare visible work before it needs attention.**
  Apply a durable manual definition with `attn automation apply`, run it on
  demand, and inspect its immutable run history. Each run creates an ordinary
  chief-owned ticket and steerable agent session with fixed automatic approval,
  stable provenance, idempotent request handling, and restart recovery. Reuse
  `--request-id` when retrying a run whose result was interrupted or uncertain.
- **Automatic rotating database backups.** The daemon now snapshots its SQLite
  database every 6 hours (keeping the last 12) and takes an extra safety
  snapshot right before any database migration, so session, ticket, and
  workspace state can be recovered if the database is ever lost or corrupted.
- **Restore the database from a backup.** `attn db restore [path|latest]`
  restores `attn.db` from a rotating snapshot (the newest one by default),
  refusing while the daemon is running and always preserving the previous
  database file rather than deleting it. Settings now also surface the
  timestamp of the most recent successful backup.

### Changed
- **The Notebook tile is now an Editor that can open any folder.** ⌘⌥N opens
  it on the active workspace's directory, the tile header shows the open root
  with a switcher (workspace / Notebook / browse), and ⌘P fuzzy-finds across
  the whole open root. Notebook-only affordances — backlinks and send-to-chief
  — still appear only when you're browsing your actual Notebook.
- **Delegated plans now have one explicit source of truth.** `attn ticket
  attach-plan` keeps committed plans in repositories that already document work in
  Git and adds a provenance reference to the ticket; otherwise it promotes the plan
  into the Notebook and retires the verified untracked staging file. Monorepo scopes
  can be named explicitly, tracked files are never deleted automatically, and
  byte-identical copies from the old lifecycle are retired during migration while
  divergent copies are preserved.
- **Ticket completion now follows clear outcome evidence instead of a confirmation
  ritual.** Agents may complete work that Victor accepted, whose requested PR
  merged, or that has an equivalent objective terminal signal; finished work still
  awaiting review remains in review.
- **Ticket notifications now protect attention without delaying handoffs.** The current assignee and successful ticket completions keep immediate delivery, while chiefs, subscribers, and other participants coalesce ordinary unread activity into one 30-minute observer-wide window. Explicit inbox reads remain immediate, and inbox watches share delivery with nudges without duplicate wake-ups.
- **Ticket updates now make agents read intervening activity before writing.** Status, comment, and attachment commands show unread updates and require a deliberate retry; app edits reject stale ticket details and refresh them before retry. Taking or subscribing to a ticket reports unread history without consuming it.

### Fixed
- **Switching profiles from inside attn no longer keeps talking to the inherited
  daemon.** `attn profile-env` clears explicit socket and resource overrides before
  selecting the profile, so the printed profile and the daemon receiving commands
  cannot silently disagree.

## [2026-07-16]

### Added
- **Black or stuck UI failures now leave useful evidence on disk.** Agent switches capture delayed app-shell health snapshots alongside the existing terminal renderer diagnostics, including frontend crashes, event-loop stalls, and native browser visibility. A React render failure now shows a persistent error screen instead of leaving an unexplained black window.
- **Ask a bounded question about another Codex session.** `attn session instructions <session-id> --question "..."` reads that session's conversation and returns a concise Luna answer with exact supporting excerpts, transcript identity, and a fingerprint. It fails closed when the transcript, model response, or evidence cannot be verified.
## [2026-07-15]

### Added
- **Tickets can now carry any regular file.** Attach HTML prototypes, images,
  archives, and other artifacts alongside Markdown; recognized text formats open
  as source in the Notebook, while opaque files remain non-executing previews.
- **OpenCode is now an opt-in plugin included with the app.** Each profile can
  install it from Settings or the CLI without an attn checkout, Bun, or a daemon
  restart. Uninstalling preserves OpenCode run data and is blocked while the
  plugin owns an active session.
- **Installed plugins now recover automatically after crashes and lost connections.**
  Attn restarts them with bounded backoff, shows their recovery state in
  Settings, and lets OpenCode resume monitoring the same native sessions without
  launching replacement TUIs.
- **OpenCode prose questions now surface as waiting for input.** Native question
  and permission requests remain authoritative, while an explicit idle turn can
  also distinguish ordinary assistant questions from completed answers without
  changing the visible OpenCode conversation.
- **OpenCode sessions now receive attn's launch guidance.** Ordinary sessions
  get their workspace context plus workflow and ticket instructions; OpenCode
  chiefs get Notebook guidance. Promotion, demotion, and resume refresh that
  guidance without changing the native OpenCode conversation or modifying the
  user's repository and global OpenCode configuration.
- Markdown tiles can now be annotated: select text to comment, redline, or apply
  quick-labels (with keyboard shortcuts), add document-wide comments, and review
  everything in a sidebar. Annotations survive file edits by re-anchoring to the
  moved text (flagged in the sidebar if the text disappears), and drafts persist
  across tile close and app restart.
- Markdown annotations can now be sent to an agent: every markdown tile is bound
  to the session it was opened from (shown in the tile header, with a dropdown to
  retarget to any session in the workspace). "Send" (or Cmd+Enter) formats your
  comments, redlines, and quick labels into a single feedback message, types it
  into the target session, and clears the draft. If the target is waiting on an
  approval prompt, nothing is sent and your annotations are kept so you can retry.

### Changed
- **OpenCode upgrades no longer require an attn plugin update.** The plugin now
  accepts stable OpenCode releases at or above 1.17.16 and can resume existing
  sessions after a forward upgrade. Older, preview, and downgrade versions are
  still rejected, while a newer incompatible server reports the concrete API
  failure through plugin health.
- **Markdown tiles now render documents on a proper reading surface.** Files open on a centered card with book-quality typography, syntax-highlighted code blocks with a hover copy button, clickable heading anchors that scroll smoothly within the tile, and a metadata card for YAML frontmatter. Dangerous links (`javascript:`, `data:`) render as plain text instead of being clickable.
- **Markdown tiles got the full GitHub-flavored polish.** `[!NOTE]`/`[!TIP]`/`[!IMPORTANT]`/`[!WARNING]`/`[!CAUTION]` callouts render as tinted alert blocks with icons, task lists show real checkboxes, wide tables scroll in place with header and hover tinting, and images referenced by relative paths load inline — click one for a full-screen lightbox (Escape or click-out to close). Prose gets smart quotes, dashes, and `:emoji:` shortcodes (command-line `--flags` are left alone), inline HTML like collapsible `<details>` blocks renders safely, and live reload no longer re-renders a document whose content hasn't changed.

### Fixed
- **Opening a new session no longer intermittently fails with "Session spawn arguments were not prepared."** When several sessions were busy, a status update arriving mid-create could drop the just-created session before its terminal was launched, aborting the create and rolling it back. The session's launch details are now captured the instant it's created, so a concurrent update can't derail it.
- **Copilot sessions no longer get stuck mid-selection or with scroll landing in the wrong place after a reload.** Copilot's TUI independently enables its own mouse tracking, and a dropped mouse-release event (e.g. releasing outside the terminal pane) could leave it believing the button was still held, producing a runaway text selection or desynced scrolling after a refresh. attn now launches Copilot with mouse support disabled since attn already owns selection and scrolling itself.
- **Commands sent to remote (SSH) endpoints work again.** The hub's connection to a remote endpoint never introduced itself to the remote daemon, which therefore rejected every command forwarded over it — registering workspaces, spawning sessions, and other remote actions failed and dropped the connection. The hub now performs the required handshake as soon as it connects.
- **The chief of staff keeps reporting agent activity even when you say you're driving.** Its guidance framed a recommended next step as a move the chief itself was staging for your approval, so "I'm driving / don't intervene" read as "your move is rejected — go quiet," and it would stop relaying what agents reported. A recommendation is now clearly advice for you to act on, not an action the chief holds pending sign-off, so it keeps surfacing regardless of who acts.

## [2026-07-14]

### Added
- **Cmd+click a `.md` path in a session terminal to open it in a markdown tile.** Instead of launching an external app, markdown files now open right in the workspace, docked beside your terminals with live reload.
- **Multiple markdown tiles.** Each file gets its own tile, so you can keep several documents open side by side. Opening a file that's already showing reuses its tile instead of stacking a duplicate, and every markdown tile remembers which session it was opened from.

## [2026-07-13]

### Fixed
- **The Present review window opens instantly on large changesets.** The tour used to show "Loading tour…" until every file's diff had been fetched and parsed, which took several seconds on big diffs. It now opens immediately — each file appears as a lightweight card that fills in with its diff as it loads, so you can start reading the first file right away.
- **The Present review window no longer lags on large changesets.** Typing a comment re-parsed and re-rendered every file's diff on each keystroke, making characters take a second or more to appear and J/K navigation land on the wrong file. Each file now only re-renders when its own content or comments change, so typing echoes instantly and navigation tracks keypresses correctly.
- **Ticket nudges now submit in Codex instead of stopping in the composer.** The
  bounded inbox prompt is explicitly framed before Enter, so the nudge starts a
  turn while retaining the approval-prompt safety fence.
- **Terminal content stays inside its pane even when the editable input host gains browser-managed content.** The rendered canvas is now anchored to the pane origin, preventing composition or editing layout from pushing its bottom rows offscreen.

## [2026-07-12]

### Added
- **Find in a note.** ⌘F inside the Notebook editor opens an in-editor search panel (matches highlighted, Enter/⇧Enter to step). Esc closes the panel first; ⌘F still opens terminal search when you're not in a text field.
- **Richer live-preview rendering in the Notebook editor.** Code fences now get language syntax highlighting, and blockquotes and horizontal rules render styled instead of as raw markers.
- **Markdown tables in the Notebook editor** now render as real tables, with raw source revealed for editing when the cursor is inside (click a row to edit it).
- **⌘B/⌘I/⌘E toggle bold, italic, and inline code in the Notebook editor.** Wraps the selection or the word under the cursor; press again to remove.
- **Images now render inline in the Notebook editor.** A `![alt](path)` on its own line shows the picture itself, with a "not found" placeholder if the file can't be located; click the image to see (and edit) its raw markdown.

### Fixed
- **Terminal panes no longer get stuck at a stale size.** Some panes could stay rendered at a stale, historical size after a session reattach — bottom or right edges painted outside the pane — until the pane was reopened. They now recover on their own.
- Terminals that still end up painted outside their pane now self-heal within seconds — the app detects the mismatch and refits the terminal automatically, and records what it repaired.
- **Undo and redo now work in the Notebook editor.** ⌘Z and ⇧⌘Z were swallowed by the native Edit menu in the packaged app and never reached the editor; they now undo/redo your edits when the editor has focus. ⇧⌘Z still zooms the active pane when you're not in a text field.
- **⌘⌥N and ⇧⌘⌥N open the Notebook again.** With Option held, macOS reports a dead-key character instead of the letter, so the notebook shortcuts never matched in the installed app and the keystroke fell through into the terminal. They now match on the physical key.
- **Three Notebook editor interaction fixes.** The "Send to chief" pill now hangs below your selection instead of covering the line above it; typing works immediately after resolving a save conflict, with no extra click needed; and a note's YAML frontmatter no longer shows stray markdown list bullets while you're editing it.
- **Relative links between notes now work in the Notebook editor.** A link like `[sibling](foo.md)` now resolves against the linking note's own folder instead of being treated as an external URL, and `#heading` links jump the editor to that heading.
- **Shell panes no longer print `^[]11;rgb:...` garbage or break interactive prompts.** Tools that query the terminal's colors (`gh pr create`'s template chooser, `glow`, and others) now get an instant answer from the session itself, instead of racing the app to respond.

## [2026-07-11]

### Added
- **OpenCode can now run as an installable attn agent.** The server-backed `attn-opencode` plugin launches an interactive OpenCode TUI inside attn, using OpenCode's configured defaults for ordinary sessions and an authenticated local server for delegated prompts. It retains the native session for resume and keeps attn’s working/idle state in sync. Delegations can pin the OpenCode provider/model and the contract-tested `low` or `max` variant, including isolated concurrent runs.
- **OpenCode sessions now surface native questions and permissions in attn.** Question-tool requests show as waiting for input, permission requests show as pending approval, and reconnecting recovers either state from OpenCode before declaring the session idle.

### Fixed
- **Closed sessions no longer leave workspace tiles that reappear in the sidebar.** Closing now removes the pane before announcing the session's departure, stale agent panes cannot be moved into another workspace, and startup repairs any orphan panes left by older runs.
- **Ticket nudges now reach active, new, and unknown sessions too.** Any live chief or delegated agent receives the same bounded ticket nudge unless it is waiting for an approval prompt, where the doorbell could answer on its behalf. Claude's optional inbox watch can still consume an update before the countdown fires.

### Changed
- **Ticket artifacts use attachment language throughout.** `attn ticket attach` now names the durable operation for adding Markdown artifacts to a ticket; its multi-file, optional state/comment, retry-safe receipt, and canonical Notebook behavior are unchanged.
- **Agent guidance now distinguishes native subagents from user-steered delegations.** “Subagent” consistently means a native worker that reports to the calling agent, while `attn delegate` creates a visible session the user can inspect and steer directly. Requests to delegate or dispatch subagents stay on the native subagent path.

### Changed
- **Ticket artifacts use attachment language throughout.** `attn ticket attach` now names the durable operation for adding Markdown artifacts to a ticket; its multi-file, optional state/comment, retry-safe receipt, and canonical Notebook behavior are unchanged.

## [2026-07-10]

### Added
- **Durable ticket attachments keep plans alive after the producing agent stops.** `attn ticket attach` copies one or more Markdown files into a visible `tickets/<ticket-id>/` Notebook directory, can change ticket state in the same operation, records a retry-safe attachment receipt, and returns the canonical paths. Ticket reads derive their current artifact list directly from that directory, so ordinary edits, renames, and deletions are reflected without reconciliation. The ticket panel can attach files, open them in the Notebook editor, copy their paths, rename them, and delete them. Chiefs and delegated agents receive role-specific guidance for continuing work from the same canonical plan.

### Fixed
- **The Present window's summary card now actually collapses when you scroll the code.** Wheel-scrolling the diff — including wheel gestures over the card itself — folds the summary to a slim strip, which you can also collapse or expand by hand at any time; previously, scrolling never folded it.

---

## [2026-07-09]

### Changed
- **The Present review window reclaims vertical space for the diff.** The title, kind, repo path, round info, drift notice, and comment count now share one compact line at the top instead of a tall stacked header. The summary card folds away once you scroll into the tour and reappears when you jump back to the Summary stop, and the redundant "End of tour" strip — which just repeated the drive bar's reviewed count — is gone.

### Fixed
- **Reloading a crashed session moves its ticket back to Working automatically.** When a delegated session died mid-run its ticket was stamped Crashed — but bringing the session back to life (reloading the dead pane, resuming the ticket, or the daemon re-adopting a still-live worker after a restart) left the ticket sitting in the Crashed column until you moved it by hand. Reviving the session now flips the ticket back to Working on its own, and crash detection is re-armed so a later genuine crash is still stamped. Intentional closes are still never treated as crashes.

---

## [2026-07-08]

### Fixed
- **Your chief keeps every delegated ticket when you switch chief sessions.** Unread ticket activity now belongs to the durable chief-of-staff role instead of the session that happened to create the ticket. The new chief picks up at the same unread position and receives future nudges, while the retired chief stops receiving role notifications. Existing active delegations are carried forward automatically.
- **Present reader polish.** The keyboard (`K`) now reaches the summary stop from the first file, the summary is the initial stop when a round opens, and jumping to an annotation in a far file no longer under-scrolls on the first press.
- **Closing a delegated session no longer marks its ticket as Crashed.** Closing an agent's pane (or tearing down its workspace) while the session still looked busy used to be treated like a process death: the bound ticket — often already sitting In Review with finished work — was stamped Crashed. An intentional close now leaves the ticket exactly where the agent last reported it, and the reconciliation verdict still posts, framed as a clean close. The close is also remembered durably, so it is honored even when the reconciliation runs late — after a daemon restart, for example. Genuine unexpected agent deaths are still detected and stamped Crashed exactly as before.

### Added
- **`attn present --wait` blocks until the review is handed back and prints the feedback inline.** An authoring agent can run it as a foreground call so its turn stays alive (the session shows as working, not falsely idle) until the reviewer submits the round, with the feedback markdown printed straight to stdout — no separate `attn present feedback` step needed. If the reviewer closes the presentation instead of reviewing, `--wait` also returns immediately with a note that the drafts were discarded, rather than blocking forever on a handback that will never arrive.
- **`attn ticket status` can now move any ticket by id.** Add `--ticket <id>` to move a ticket other than your own bound one — from any session, no ownership required. The existing form (no `--ticket`) still just moves your own bound ticket, unchanged.
- **Present now tracks your review progress and gives you a fuller keyboard model.** Mark a file reviewed with `R`, or just keep moving with `J`/`K` — leaving a file with `J` marks it reviewed automatically, jaunt-style. Progress shows in the file rail (a header count and thin progress bar, plus a checkmark and dimmed styling on reviewed rows) and in a new bottom drive bar with its own progress meter, keyboard hints, and the "Submit review" button (now bound to `S`). Each file's diff header also gets its own Reviewed toggle. The submit dialog lists any files you haven't walked yet as an advisory note — it never blocks submission. Marks are saved locally per round, so they survive a window reload but start fresh on a new round.
- **Present's file rail is more informative.** Each file row now shows its line change count (`+added`/`−removed`) and a chip with its comment count, when it has any. A new pinned "Summary" row at the top of the rail jumps you back to the round's summary card.
- **Present now groups files so big rounds stay navigable.** The rail splits into Tour, Other, and Skipped sections. "Other" covers files the round actually changed but the presenter didn't call out in the tour — they're appended to the end of the document as regular diff cards, with full stats and comments like any tour file. Skipped files render de-emphasized at the very end. Only Tour and Other files count toward review progress and the submit dialog's coverage note; skipped files are excluded from both.
- **Present manifests can now pin author annotations to specific lines.** A file entry can add `annotations`, each pinning a note or an ordered thread to a substring anchor, a single line, or a line range. attn resolves anchors against the pinned head commit when the presentation opens, so a broken anchor is caught immediately instead of silently failing later — `attn present validate` checks anchors locally too. An anchor that matches more than one line still opens, with a warning naming the ambiguity.
- **Agents now get built-in guidance for authoring Present reviews.** The attn skill gained a present reference covering manifest authoring, voice, reading order, annotations, and the validate/open/feedback loop.
- **Author annotations now render inline in the Present reader.** They show up as read-only comment threads right at their pinned line, ahead of any reviewer comments at the same spot, and count toward the file rail's comment chip. A "Reply" button lets you answer one without hunting for the gutter control. An annotation pinned to a line outside the visible diff still shows up, re-anchored to the nearest visible line with a small caption noting where it actually points. `N`/`P` jump between every annotation in the round, in document order.
- **Mermaid diagrams now render in presentation summaries, file notes, and annotation/comment bodies.** A fenced ` ```mermaid ` code block in a round summary, a file note, or a review/annotation comment now draws as a diagram instead of raw text, matching the app's light or dark theme; a bad diagram falls back to showing the original code rather than breaking the view. Ticket descriptions and comments also now render as markdown.
- **Present's submit dialog now offers Approve, Submit feedback, and Close.** Approve hands the round back marked approved (comments are still welcome alongside — approve-with-nits) and marks the presentation approved. Submit feedback is the existing handback, now explicitly recorded as feedback rather than approval. Close lets you dismiss a presentation without reviewing it — it discards any draft comments and closes the presentation with no handback to the author. Opening a new round on an approved or closed presentation reopens it.
- **Mermaid diagrams now render in notebook and dock markdown tiles.** A fenced ` ```mermaid ` code block in a markdown tile now draws as a diagram instead of raw text, matching notebook/dock tiles onto the same shared markdown renderer used elsewhere in the app.

### Fixed
- **Codex chiefs now wake reliably when delegated work reports back.** Claude chiefs still monitor ticket updates live, while Codex chiefs rely on attn's existing ticket nudge instead of starting a background watcher that consumed the update without waking their turn.

## [2026-07-07]

### Changed
- **Present is now a continuous tour, not a file-by-file viewer.** The Present window renders every file in the round as one scrollable sequence, in the presenter's reading order — scroll (or click a file in the rail) to move through the whole change set instead of clicking each file to swap the view. Per-file presenter notes appear as callouts above their file, the round summary stays pinned at the top, and an end-of-tour footer confirms how many files you've reviewed. Inline commenting works exactly as before, including multiple open comment boxes across different files at once.

### Added
- **Comment boxes in Present are now GitHub-style.** Multiple comments can now be open at once: the hover "+" button keeps working while a draft is open, each comment saves or cancels independently, and Escape closes the most recently opened box first.
- **The terminal now opens hidden-URL hyperlinks with Cmd+click.** Label-style links like Claude Code's "Learn more" — where the visible text gives no hint of the destination — now open the URL hidden behind them, including links whose target is a file path.

### Fixed
- **The Present window now opens scrolled to the top.** A freshly opened diff no longer arrives scrolled away from the beginning, and the first click won't jump and misplace a comment — the diff stays anchored until you scroll it.
- **Copilot sessions now receive the attn skill.** The bundled attn skill (delegation, tickets, workspace context, notebook, workflow, chief-of-staff guidance) was only ever installed to `~/.claude/skills/attn` and `~/.agents/skills/attn`, so a Copilot-driven session had no way to learn what "chief of staff" or the rest of attn's vocabulary meant. It's now also installed to `~/.copilot/skills/attn`, kept identical to the Claude/Codex copies and pruned of stale files the same way.
- **Selecting terminal text no longer occasionally gets stuck extending.** A drag-selection relied on the mouse button's release event reaching the terminal to stop, plus a `buttons`-bitmask check as a backstop. If the release happened outside the app's window (alt-tabbing away mid-drag, releasing over a native dialog, a context menu interrupting the gesture) that bitmask could go stale, so the selection kept growing on the next mouse movement even with no button held. Losing window focus or an interrupted pointer gesture now force-finalizes the selection immediately, matching the same safeguard already used for pane drag-and-drop.

## [2026-07-05]

### Removed
- **Standalone diff-review panels and comment popups are gone — review now happens in the Present window.** The diff changes panel (⌘⇧G) and its detail panel (⌘⇧E), which held the inline review-comment UI (create, edit, resolve, delete), have been removed from the main window. The comment popup that appeared on diff clicks is gone too. Guided review already lives in the Present window (shipped earlier), so this is a cleanup of dead code — no loss of capability.

### Added
- **Ticket chip on the agent pane.** A delegated agent's pane header now carries a chip for its bound ticket — the ticket title, a status-colored marker, and an unread-activity dot. Clicking it opens the full ticket over the terminal so you can change status, add a comment, edit the description, or resume the agent right there; clicking the chip again, pressing Escape, or closing the panel returns you to the terminal. Steering an agent by editing its ticket is now one click instead of a trip through the ticket board.
- **`attn ticket show <ticket-id>` for agents.** Agents can now pull a ticket's full record over the socket — description, the complete activity thread (status changes, comments, verdicts) with full bodies, and attachments — the same detail the app's ticket panel shows, but non-consuming: unlike `ticket inbox`, it never advances any session's unread cursor, so it can be re-read any time.
- **Delegate: `--cwd` and `--worktree` now compose.** `attn delegate --cwd <dir> --worktree <branch>` creates a worktree of the repo at `<dir>` and places the new workspace there, instead of being rejected. Over-long auto-derived names (e.g. from a worktree folder like `attn--feat-some-long-branch`) are now truncated instead of failing the delegation; an explicit `--name` that is too long still errors as before.
- **`attn journal append` CLI command.** Appends an entry to the notebook's daily journal (`journal/<date>.md`) through the daemon instead of editing the file directly, so an agent (or the chief of staff) can add a journal entry without racing the daemon's own journal writes.
- **Ticket inbox now reports when the user was last active in the app**, so watching agents can decide whether to notify or hold.
- **Reconciliation verdicts now get a ground-truth check on the PRs they mention.** When an orphaned-ticket reconciliation verdict mentions a pull request that turns out to be already merged or closed — checked against attn's tracked PRs, with a quick GitHub lookup for ones attn isn't tracking — the posted comment gets an extra "Ground-truth check" line flagging that the verdict text may be stale on that point. A verdict claiming "merge pending" hours after the PR actually merged no longer stands unchallenged.

### Fixed
- **Resuming a ticket whose session was closed now reliably reopens the agent.** Pressing **Resume** on a ticket whose bound session had been closed (or after an app restart) could fail with "Session spawn arguments were not prepared." and roll the whole operation back — a race between the frontend seeding the new session and the daemon's own state broadcasts. The daemon now owns the entire resume, so Resume reliably reopens the agent in the ticket's directory with its prior conversation restored. If the session is still open, Resume just focuses it instead of opening a duplicate.
- **Reloading an agent no longer crashes its ticket.** Reloading a delegated agent's session (session actions → Reload) used to look like a process death to the daemon: the bound ticket was stamped Crashed and a pointless reconciliation verdict was posted against a perfectly healthy session. A reload is now a recognized lifecycle transition — the ticket stays in its column and no reconciliation runs. Real crashes are still detected exactly as before.
- **Reload no longer races the pane teardown.** The reload's own kill could be mistaken for the agent quitting cleanly, closing the pane (and its workspace) out from under the respawn and failing the reload with "unknown workspace". The session now stays put for the whole kill → respawn window.
- **The presentation review window now closes when you submit.** Submitting a review left the window open; it now closes automatically once your review is handed back.

## [2026-07-04]

### Added
- **`attn debug` CLI.** New `attn debug ls|incidents|diagnostics|daemon-log` subcommands read the frontend's disk-based debug logs and the daemon log for the active profile, with `--tail`, `--grep`, and (for `daemon-log`) `--since` filters — no more hand-rolled `cd`+`tail`+`jq` into `~/Library/Application Support/com.attn.manager*/debug` and `daemon.log`.
- **`attn vision-check <image> <question>` CLI command.** Answers a question about a screenshot or image with a single, tool-less LLM call, so an agent can ask about an image without pulling it into its own context.
- **Pin the chief-of-staff's reasoning effort, per agent.** Settings → Agents → "Chief-of-staff model & effort" now has an effort selector next to each agent's model override (Claude: low, medium, high, xhigh, max; Codex: minimal, low, medium, high, xhigh). Leave it on "Agent default" to use the agent's own default. Only chief-of-staff launches are affected — regular sessions are unaffected.

### Fixed
- **Changing font size no longer risks blank or misrendered terminals when many panes are open.** Adjusting the terminal font size used to rebuild every open pane's terminal (visible and backgrounded), which under enough open panes could exhaust the app's GPU rendering resources and leave a pane permanently blank or garbled until reopened. Terminals now update in place to the new font size instead of being rebuilt.
- **Terminals now recover automatically if the app's GPU rendering context is lost.** Previously a pane hit by a GPU context loss showed a permanent error asking you to reopen it; it now rebuilds its renderer in place within a fraction of a second, keeping the session's content and scrollback.
- **Switching back to a workspace after resizing the window no longer leaves the terminal cut off at the bottom.** If the window shrank while a workspace was in the background, revealing it could land an oversized terminal grid that never corrected itself; the app now detects and fixes this right after the workspace becomes visible.

## [2026-07-03]

### Added
- **Notifications when background work fails.** attn now has a notifications feed — the bell in the sidebar, with an unread count — that tells you when a background task gives up after exhausting its retries (context compaction, session summaries, workspace narration, or ticket reconciliation). Open a notification to read what was running and the underlying error, and retry it right there. Notifications persist across restarts and are marked read as you view them (with a "Mark all read").
- **Background tasks moved to Settings.** The durable task runner's list — every queued, running, failed, or dead background task with its attempt count, next attempt, last error, and a Retry — now lives in its own **Settings → Background Tasks** section. It used to hang off the Notebook's sidebar, but these tasks are a global concern, not a notebook one, so the Notebook's Tasks section is gone.

### Fixed
- **Orphaned-ticket reconciliation no longer fails on large transcripts.** The background classifier that judges a dead session's work now builds its verdict from a small, deterministically extracted slice of the conversation (the original request, any re-scoping, and the agent's last status turns) inlined into a single cheap model call, instead of agentically reading the whole transcript file. A multi-megabyte transcript used to blow the run's budget cap and post a misleading failure note; now it costs the same as any other.

## [2026-07-02]

### Added
- **Font size settings, with an independent taskboard size.** Settings → General → Appearance now has Font Size controls: an App size (the same scale ⌘+ / ⌘− adjust, now visible and adjustable in one place) and a separate Taskboard size for the ticket board and ticket details. The taskboard matches the app size until you change it, and a "Match app" button reverts it. Both persist across restarts.
- **Cap the context window for the chief of staff and headless runs.** Two new settings under Settings → Agents ("Context window caps") let you set the token threshold at which auto-compaction kicks in for the chief-of-staff session and for headless runs (keeper narration, ticket reconciliation, workflow subagents), instead of waiting for the model's full window. Both default to 128,000 tokens. This keeps the event-driven chief cheaper on every cache-cold wake — its durable state lives on disk, so compaction is nearly free — and keeps one-shot background runs from ballooning. Regular delegated interactive sessions are never capped: their in-context state is yours to keep. Works for both Claude and Codex agents.

### Fixed
- **The orphaned-ticket verdict no longer breaks on your MCP setup — and when it does fail, it tells you why.** The background classifier that judges a dead session's work was inheriting the user's claude.ai account connectors (Slack, Gmail, Drive, Calendar), so a connector that was slow or needed re-authentication could sink an otherwise-healthy run; classifier runs are now fully isolated from user MCP configuration (they only read the dead session's transcript). And a failed run's "could not determine the outcome" comment now includes the actual error output instead of an opaque generic label, so a failure is diagnosable from the ticket itself. The classifier is also told to judge against what you explicitly re-scoped or authorized in-session, not just the original brief's wording.
- **You can post comments from the ticket detail panel again.** The panel's comment box had no usable way to submit — the "Add comment" button was rendered in an undefined accent color that painted it invisibly against the panel, and there was no keyboard shortcut — so a comment typed in the app couldn't be posted (only the `attn ticket comment` CLI worked). The button is now visible, and **⌘Return** (Ctrl+Return off-mac) posts the comment without leaving the field; plain Enter still adds a newline. The button stays disabled until you've typed something and while a post is in flight, clears on success, and shows an error if the post fails. The same missing accent/error colors also left ticket status accents and error text uncolored throughout the panel; those now render as intended.

## [2026-07-01]

### Added
- **The board now tells you when a ticket lost its agent — and what the agent left behind.** When a session dies while its ticket is still open (in any column short of Done/Failed/Crashed), attn no longer leaves the board silently wrong. The ticket gets a red "orphaned" badge on its board card and in its detail panel, and a small background classifier reads the dead session's transcript against the ticket's brief and posts a verdict comment on the ticket: whether the work looks done, partially done, interrupted, or blocked — with what's left and the evidence. Your chief of staff is notified through the usual ticket inbox. Nothing moves columns automatically: crashes still get their Crashed stamp (now with a verdict comment explaining what was in flight), and everything else stays put for you or your chief to decide. If the outcome can't be determined (missing transcript, classifier failure), the ticket says so instead of staying silent. The badge clears on its own when the ticket is reassigned or its agent session is resumed. A periodic sweep also catches orphans from before this feature or from daemon restarts.
- **Pin a delegated agent's model and effort.** `attn delegate` accepts `--model <alias|id>` and `--effort <level>` to launch that one delegation with a specific model and reasoning effort (Claude's native `--effort` levels, Codex's `model_reasoning_effort`), instead of silently inheriting the machine's default. Omit them and nothing changes; agents without a native mechanism (e.g. Copilot) reject the flags up front.

### Removed
- **The automated review loop is gone.** The standalone review-loop feature — the SDK-managed iterating loop, its session sidebar bar, `attn review-loop` CLI, and related settings — has been removed. Diff comments, PR reviews, and the workflow engine are unaffected.

## [2026-06-30]

### Fixed
- **A delegated agent stays focused on its own task instead of handing it off again.** A delegated agent could misread attn's guidance as a license to delegate onward — spinning up a *third* agent for one of its own subtasks, in a session you weren't watching. Now every delegated session is told up front that it's a worker, not a coordinator: it does the assigned work itself and uses its own internal helpers for subtasks, only creating a new visible attn agent if you explicitly ask it to. (attn also now cleans up stale guidance files from older installs that could keep teaching the old behavior.)

## [2026-06-29]

### Added
- **Run agents unattended, and pin your chief's model.** Settings › Agents adds two controls. **Auto-approve** launches managed agents in their native auto-approve mode so they keep working without stopping at every permission prompt — off by default, and yolo sessions already bypass approvals regardless. **Chief-of-staff model** pins the model a chief-of-staff session launches with, per agent (Claude or Codex); leave it blank to use the agent's own default. Both apply to sessions started afterward.
- **Agents can read the board and comment on any ticket.** Agents can now see every ticket, not just their own: `attn ticket list` prints the board (id, column, assignee, title; `--json` adds each ticket's description), which is how a chief surveys all its threads and finds a ticket's id. With an id in hand, `attn ticket comment <ticket-id> -m "<note>"` leaves a one-shot note on any ticket — not just the one an agent is working — so a delegate can chime in on a sibling's work or flag something for the chief. The ticket's people (its assignee and your chief) are notified, but commenting does not subscribe the commenter: it won't then be pinged about that ticket's future activity.
- **Agents can subscribe to a ticket to follow it.** `attn ticket subscribe <ticket-id>` opts an agent into a ticket's notifications — the standing-interest counterpart to a one-shot comment — so future activity on a ticket it doesn't own nudges it and lands in its inbox (and the first inbox after subscribing also catches it up on the ticket's history). Useful for a chief tracking a thread it didn't create, or an agent whose work depends on another's. `attn ticket unsubscribe <ticket-id>` opts back out.
- **Agents can take a ticket.** `attn ticket take <ticket-id>` claims a ticket — the agent becomes its assignee — for picking up an unassigned backlog ticket or handing work to itself. Taking one already assigned to someone else requires `--confirm`, so an agent can't silently take over a sibling's active work; without it the command refuses and names the current assignee. The displaced assignee is notified of the handover, and the taker's next inbox catches it up on the ticket's history.

### Changed
- **Ticket nudges now wait, show themselves, and never land mid-sentence.** When an idle agent has unread ticket activity, attn no longer types the nudge into it instantly. Instead a short countdown (default 30s) runs first, shown as a bar on that session's sidebar row and a strip across its tile, so you can see a nudge coming. The session you're currently looking at never auto-fires — its countdown pauses, and switching away resumes it — and a nudge is never typed into a session you've touched in the last few seconds, so it can no longer splice onto a prompt you're still typing and submit the garbled line. The automatic countdown only ever runs while an agent is idle, but the session you're focused on always offers a "deliver now" button so you can hand it the nudge on demand whatever it's doing — including a busy or just-restarted agent. The one hold-back is an agent stopped at an approval prompt, where the nudge's Enter could answer the prompt, so there it stays a quiet "unread activity" marker.
- **Delegated agents confirm with you before completing a ticket.** A delegated agent now treats closing its ticket as your call: when it believes the work is done it asks you to confirm and waits for your go-ahead before reporting `completed`, instead of closing the ticket on its own. It still reports the other states (in progress, needs input, ready for review, failed) as they happen.

### Fixed
- **Delegated agents no longer nudge themselves about their own brief.** A freshly delegated agent already receives its brief when it starts, so it no longer gets a spurious "new ticket activity — check your inbox" prompt about that same brief the moment it goes idle. Agents are now only nudged about genuine new activity on their own ticket (a steer, or a status change they didn't make).

## [2026-06-28]

### Added
- **Create backlog tickets without delegating.** `attn ticket new --title <t> [--description <d>] [--id <slug>]` files an unbound ticket in the Todo column — for capturing work you're not handing to an agent yet. Agents now know that tickets are something they can create on your request.
- **Start a session as your chief of staff.** The new-session/workspace dialog has a "create as chief of staff" toggle — shown only when you don't already have a chief, and only for Claude and Codex — so a brand-new agent launches already running the chief operating guidance, instead of creating it first and then promoting it.

### Changed
- **Your chief of staff reacts the moment delegated work changes.** Previously, when an agent the chief delegated finished, got blocked, or crashed, the chief found out only the next time you prompted it — the update sat unseen on the board. Now the chief watches its delegated tickets and surfaces a completion, a question, or a failure to you proactively, with a recommended next step, instead of going quiet after handing work off. As a safety net, attn also pokes an idle agent that has unread ticket activity it isn't already watching, so nothing stays silently unread.
- **Making a running session your chief of staff now takes effect immediately.** Turning the chief role on (or off) reloads that agent in place — keeping its conversation intact — so the chief operating guidance actually applies to the running agent right away, instead of taking hold only the next time it happened to restart.

## [2026-06-27]

### Added
- **Track delegated work as tickets, on a board.** Delegating an agent now opens a durable **ticket** bound to that session, so handed-off work has a tracked home instead of vanishing into a running agent. The agent reports its own progress — working, needs input, ready for review, done, or failed — with `attn ticket status`, and you watch it move on a new full-window **ticket board** (open it from the sidebar, the ⌘K menu, or ⌘⇧T): columns for Todo · Working · Blocked · In Review · Done, with filters for what's **blocked**, **in review**, or **closed today**, and finished-bad work (failed or crashed) collected in a Closed lane under Done. Open any ticket to see its description, status, full history, and attachments updating live; from there you can comment, re-brief the agent, change its status, **resume** a stopped session right where it left off, and pick up files the agent handed over with `attn ticket attach`. Your chief of staff runs this hands-off: once it has delegated, recorded the work, and reported back, it follows progress on the board instead of hovering over a working agent — surfacing what an agent reports and teeing up the next step for you to decide, rather than signing off on the work itself. This replaces the former `attn dispatch` commands and their separate coordination store; delegating works as before, it just opens a ticket now.

### Fixed
- **Keyboard shortcuts work on the dashboard and empty workspaces again.** When no terminal was on screen — the home dashboard, or a pinned/empty workspace — the app could miss keystrokes until you clicked into the window, so shortcuts (even ⌘K) did nothing. The app now keeps keyboard focus on those views, so shortcuts respond immediately on launch and after switching back to the app.
- **A terminal's last rows no longer get cut off outside the window.** Under some conditions — most often after splitting a workspace into several stacked panes, or making the window short — the bottom one or two lines of a terminal could render past the edge of its pane and stay there: invisible, and impossible to scroll into view, until you restarted the app or cycled away and back to the workspace. A safeguard meant to ignore transient/garbage size measurements was also rejecting legitimately small panes, leaving the terminal larger than the space it had. It now keeps the terminal sized to its pane so every row stays on screen (the same fix covers the right-most columns being clipped in very narrow side-by-side splits).

## [2026-06-26]

### Fixed
- **`attn list` now shows pinned workspaces even when they are empty.** The command returns workspace snapshots alongside live sessions, so chief-of-staff agents can see a pinned workspace's ID, name, directory, and pinned state before delegating into it instead of creating a duplicate workspace.

## [2026-06-24]

### Added
- **Pin workspaces to keep them in the sidebar even when empty.** A workspace can now be toggled pinned/unpinned from the sidebar. A pinned workspace survives its last session closing and daemon restarts — it stays visible and ready for a new agent launch. Existing tile-only and context-based workspace retention continues to work alongside pinning.

### Changed
- **Delegated agents and their workspaces now get real, readable names.** `attn delegate` takes `--name` (replacing `--label`); it names the agent and, when the delegation creates a new workspace, the workspace too — so a delegated workspace shows a human name in the sidebar instead of its worktree folder. Omit `--name` to default to the directory name. Names are capped at 16 characters and must be unique (a workspace name across all workspaces, a session name within its workspace); when a name is too long or already taken — including a too-long worktree-folder default — the command fails with a clear message telling you to pass `--name`.
- **Delegated agents now report explicit outcomes instead of assembling coordination JSON.** The new `attn dispatch update`, `block`, `review`, `complete`, and `fail` commands capture the work state directly, keep concise summaries separate from optional detailed reports, check unread chief messages before handoffs, and return a short confirmation instead of echoing the entire assignment. Notebook handoffs likewise require an explicit `--review` or `--complete` outcome.

### Removed
- **Removed `attn dispatch report` and `--coordination-file`.** Raw coordination envelopes and unstructured reports are no longer accepted; every delegated-agent update now has a typed outcome.

## [2026-06-23]

### Added
- **The chief of staff can now delegate to GitHub Copilot.** Copilot joins Claude and Codex as a delegation target: the chief spins up a Copilot session with the brief, and the agent starts in an interactive session that runs the brief and stays open for follow-up steering. Ordinary (non-delegated) Copilot sessions are unaffected.

### Changed
- **A delegated agent that crashes or is killed mid-work now surfaces as a failure to its chief.** When a chief-of-staff dispatch's session ends, attn now tells a clean stop from a real crash: a session cut off while it was still working, starting up, or waiting on a tool approval is reported as a failure (`[failed]`), while a session that closed from a settled rest — or one attn couldn't classify — stays the neutral "ended" introduced with `dispatch watch`. attn still never claims a success the agent didn't report; this only makes a genuine crash visible instead of letting it look like an uneventful end.
- **Your chief of staff no longer looks busy while it's only watching.** When the chief of staff arms a background monitor to watch the agents it delegated (or a background polling loop), attn used to show it as actively working — a solid green/active dot — even while it was just waiting for something to happen. A chief watching several delegations therefore looked permanently busy, and the "is the chief actually working?" glance lost its meaning. The chief now settles back to idle once its turn ends with only background watching left (or stays the quiet "scheduled" blue if it's parked on a timed wake-up), and shows as working only when it's genuinely doing something. This applies to the chief of staff only; every other session behaves as before.

### Fixed
- **Long Notebook notes keep their rendered formatting and cursor position while you edit.** Moving the cursor beyond the first few thousand characters no longer turns the rest of a note back into raw Markdown or sends ArrowUp to the properties card. Clicking into the body also leaves the frontmatter card stable; raw YAML appears only when you click the card to edit it.
- **Chief-of-staff delegations no longer disappear into muted workspaces.** Delegating into an existing muted workspace now brings that workspace back into the sidebar, and `attn list` marks sessions whose workspace is muted so the chief can see that state before choosing a target.
- **Delegated Codex agents keep their attn identity when working in child directories.** An agent launched in a shared parent directory could lose its session ID and attn wrapper path after running tools from a branch-specific child worktree, so tracked reports, inbox access, and workspace-context publication failed with "no session." Managed Codex launches now preserve the correct session routing across tool working directories and workspace placement modes.

## [2026-06-22]

### Added
- **See which sessions your chief of staff started.** Sessions the chief of staff delegated now carry a small "↳" marker in the sidebar, next to where the chief's own badge sits — so at a glance you can tell the agents the chief spun up from the ones you started yourself. Only delegations that came from the chief get it; a plain hand-off between two regular sessions doesn't.
- **Delegated agents can hand a large artifact back through the Notebook.** A delegated agent's report to its chief is meant to be a short update, so an agent that built up a full report or document with you had no way to forward it. It can now stash that artifact in the Notebook and report back just a reference (`attn dispatch handoff --file <artifact> --to <notebook-path>`); the chief decides whether to leave it, move it, or promote it into the knowledge base. The agent only writes where the chief (or you) designated — it never invents a location.
- **`attn dispatch watch <id>` streams a dispatch's meaningful events and exits when it ends.** A new blocking command that prints one line per event worth waking a chief-of-staff agent — an explicit completion (with the agent's summary and next action), a reviewable handoff, a genuine blocker/decision-request, or an explicit failure — and stays silent for routine mid-work tool-permission prompts. It always emits and exits when a dispatch reaches a terminal state, so it never hangs; but silence implies neither success nor failure: a dispatch that simply stops without reporting an outcome surfaces as a neutral "ended", not a failure. It's the event primitive a chief watches per delegation instead of polling.

### Changed
- **The chief of staff is now blue.** The chief-of-staff badge (in the sidebar and the dashboard) and its related controls — the "Make chief of staff" action and the transfer confirmation — moved from the app's orange accent to a distinct blue, giving the chief its own identity and setting the new delegated-from-chief marker (which shares that blue) apart from everything else.

## [2026-06-21]

### Fixed
- **`⌘W` in a docked Notebook tile now closes the Notebook, not the terminal beside it.** When a Notebook tile sat next to a terminal pane, pressing `⌘W` while reading or editing a note closed the previously-focused terminal pane (ending that session) instead of the note you were looking at. `⌘W` now closes the focused tile.
- **The last line of a terminal is no longer cut off at the bottom of the window.** When a session's terminal was sized one row taller than the window could actually show — for example after the window's height landed on an awkward boundary, or when the session was opened at a size different from where its grid was last set — the bottom line (your prompt, or attn's `auto mode on` status line) got clipped at the window edge. The terminal now re-asserts a row count that fits the visible area, so the last line stays fully on screen at any window size.

### Added
- **Dock the Notebook beside your terminals.** The Notebook no longer only opens fullscreen — you can now dock it as a tile in a workspace, next to your panes, with `⌘⌥N` or the action menu ("Open Notebook tile"). It's the same live notebook — folder tree, live editor, context rail, send-to-chief — and it folds its side panels away as the tile narrows so a note still fits. Each tile remembers the note it was showing and reopens to it, you can have more than one tile open on different notes, and the layout survives restarts. (`⌘⌥⇧N` still opens the fullscreen view.)
- **Jump to any note from a Notebook tile with `⌘P`.** A fresh notebook tile opens straight into a fuzzy file finder — start typing and it matches notes by name or title across the whole notebook, even with scattered letters (e.g. "kbidx" finds `knowledge/index.md`). Arrow keys move, Enter (or a click) opens the note in that tile, and Esc drops you back to the folder tree. Already reading a note? `⌘P` re-summons the finder for just that tile.
- **Fold the Notebook's side panels away to focus on a note.** The file tree and a note's context rail each gained an edge handle — click it to collapse that panel to nothing so the note fills the width, and click again to bring it back. Folding keeps your place: the editor and your scroll position are preserved and nothing reloads.
- **The Notebook header tells you more at a glance.** A small "chief" indicator lights up while your chief-of-staff agent is working, and each note's title now carries a kind badge (note or journal).
- **Broken Notebook links are flagged as you write.** When a note links to another note that doesn't exist — a typo in the path, or a note you haven't created yet — the link now shows in red with a ⚠ instead of looking like a working link. Links to real notes stay normal, and external links (http/https, email) are never flagged. If an agent or you create the missing note, its links clear their flag once the Notebook refreshes.
- **Open the Notebook from the sidebar, and find notes with `⌘P` there too.** A Notebook button now sits in the sidebar toolbar (next to the diff and PRs buttons) to open the fullscreen Notebook — `⌘⌥⇧N` still works as well. And the `⌘P` fuzzy file finder, previously only in notebook tiles, now works in the fullscreen Notebook: press `⌘P` to jump to any note by name or title, with Esc closing the finder first (a second Esc closes the Notebook).
- **Your chief-of-staff session can't be closed by accident.** The chief of staff — the profile-wide orchestrator that coordinates your other agents — is now protected: `⌘W` and the close-session action no longer close it, so a stray keystroke or misclick can't tear it down. A brief hint reminds you it's protected; to close it deliberately, unset its chief-of-staff role first. Every other session still closes exactly as before.

### Changed
- **The command palette (`⌘K`) now lists only the Notebook tile.** "Browse the Notebook" was removed from `⌘K` in favor of the new sidebar button; "Open Notebook tile" stays.
- **New worktrees start from the latest origin/main by default.** When you create a worktree in the new-session dialog, "Start from origin/&lt;default branch&gt;" is now the pre-selected, leading choice — so your new branch is cut from a freshly-fetched upstream main, not from whatever branch the source location happened to be sitting on (which could be days stale). You can still pick "Start from &lt;current branch&gt;" to branch off your in-progress work. A repo with no matching remote branch falls back to the current checkout instead of failing.

### Fixed
- **A Notebook note no longer jumps to the top while you're reading it.** When a file changed in your Notebook — an agent editing the very note you're reading, or any unrelated background write — the note used to scroll back to the top and lose your place. Now your scroll position is kept: an unrelated change leaves the open note untouched, and when the note you're reading is updated on disk its new text is woven in without moving you.
- **attn's background AI runs no longer clutter your `~/.claude` folder.** The short, headless Claude calls attn makes in the background — classifying whether a session is waiting on you, the review loop, and the Notebook's session summaries and journal narration — were each leaving leftovers in Claude Code's `~/.claude` store: a full session transcript per classification/review run, and a brand-new throwaway project folder (with spilled tool output) on every Notebook summary. These one-shot runs now disable session persistence and share a single stable scratch folder, so they stop accumulating files there. attn never deletes anything inside `~/.claude`.
- **A finished session now ends cleanly instead of looking like a crash.** When a session is stopped, closed, or wraps up its work, attn tears it down with a normal termination signal — but the terminal used to report that as a bare `[Process exited with code 143]`, which reads like something broke. Expected endings (a clean exit, or a normal stop/close) now show a calm `[Session ended]`. Genuine failures — a non-zero exit code, or a crash/force-kill — still show the exit code so real problems stay visible.

## [2026-06-20]

### Changed
- **Read and edit Notebook notes in one place — the Edit mode is gone.** Opening a note now shows it as rendered markdown you can type straight into, the way Obsidian's live preview works: headings, **bold**, *italic*, `inline code`, and links render as you read, and the raw markdown of the line your cursor is on reveals itself so you can edit it. There's no more View/Edit toggle, and your changes save automatically (no Save button) — you still get a heads-up if the note changed on disk underneath you, and notes stay plain `.md` files.
- **The Notebook sidebar is now a real folder tree.** Instead of fixed groups, the sidebar mirrors the actual folders and files under your Notebook folder — expand and collapse directories to find anything, and the tree refreshes as agents and external edits land. You can now open and edit any text file there, not just `.md` notes: plain text files open in a simple editor that autosaves the same way, while images and other binary files show a "preview not available" placeholder for now. Markdown notes keep their live editor, backlinks, and "send to chief".
- **A markdown note now has a context rail — its outline and backlinks.** Open a note and a panel on the right lists its headings as an outline; click any heading to jump straight to it. The "linked from" backlinks moved off the bottom of the page into this rail too, each showing the linking note's title and path, and both sections fold away when you want more room. Plain-text and image files don't have a rail.
- **Notebook notes render lists, checkboxes, and code blocks inline.** Bullet lists show as real bullets, `- [ ]` / `- [x]` task items render as checkboxes you can click to tick off (it writes the change straight back to the note), and fenced code blocks render as a monospace panel — all in the same live editor, with the raw markdown still revealing on whatever line your cursor is on.
- **A note's frontmatter shows as a properties card, not raw YAML.** When a note opens with a `---` block, it now renders as a tidy card at the top — type, summary, tags, sources, and dates — instead of a wall of `key: value` lines. The note's title is its first `# heading`; the card carries the properties only, so a note has one title, not three. Click the card to drop into the raw YAML and edit it; click back into the note and the card returns. The file on disk stays exactly the same plain markdown.
- **A note's title is its first `# heading`.** Backlinks and note lists now show a note's real title — its leading `# heading` — instead of falling back to the filename. A note has one title (the heading); frontmatter holds properties only. Journals and the chief inbox already lead with a heading, so they're unaffected.

### Added
- **Choose where your Notebook folder lives.** Settings → General now has a Notebook Folder picker, so you can point attn's durable Notebook — your dated journals and knowledge base — at any folder you own instead of the default `~/attn-notebook` (separate per profile). Browse to a folder or type a path, and the picker shows where the Notebook currently resolves to; leave it blank to fall back to the default. attn starts using the new folder right away — your existing notes aren't moved, so move or sync the folder yourself if you want the current contents to come along.
- **Configure the keeper's background work — and switch it off with one toggle.** Settings → Agents now has a single Keeper section that gathers all of the keeper's background duties: session summaries, journal narration, and workspace-context compaction. Each duty has its own agent and model picker (with recommended defaults — Haiku for summaries, Sonnet for narration), so you can dial cost and quality per duty. A new **Background tasks** master switch at the top turns every keeper duty on or off together; while it's off the keeper queues and runs no background work, though your picks stay saved, and turning it off won't interrupt a run already in flight.

### Fixed
- **Clicking a Notebook note opens it instantly.** Switching notes no longer briefly leaves the previous note's text — or its "linked from" backlinks — on screen under the newly-selected one. The note you click now renders right away; its backlinks (which scan the whole notebook) show a brief "finding backlinks" state and fill in a moment later, instead of holding the content back or lingering from the note you just left.
- **Background work (journal entries, summaries, context compaction) no longer stalls behind a stuck task.** A leftover task record from an earlier version of attn could be picked up by the background worker but never completed, so it was re-run on a tight endless loop — spiking CPU, flooding logs, and starving every other queued job behind it. attn now ignores these stale, unrunnable records so the queue drains and your journal and summary jobs run again.

## [2026-06-19]

### Added
- **attn can now run durable multi-agent workflows — off by default.** When you turn it on (Settings → Agents → Workflows), a managed agent can orchestrate a *workflow*: a script that fans work out across several sub-agents — in parallel or in ordered stages — and records every step, so you can watch it run, come back to it later, and resume it where it left off. It's opt-in twice over: the feature ships off, and even with it on an agent only starts a workflow when you ask for one per task ("attn workflow …") or hand it the whole session ("hypercode"). While it's off, attn won't start a workflow and agents aren't told the capability exists — and turning it off never interrupts a run that's already going.

### Changed
- **A finished workspace's knowledge-base project is filed away automatically.** When you remove a workspace, the keeper now moves that workspace's linked knowledge-base project folder into `knowledge/archive/`, so your active `knowledge/projects/` view stays focused on work that's still live. Anything promoted into `areas/` stays put and nothing is deleted — the project is just archived.

## [2026-06-18]

### Changed
- **The Notebook's "memory" became a knowledge base the chief keeps by editing files directly.** The durable Notebook's distilled-notes layer is reframed from "memory" into a **knowledge base** organized the PARA way — `projects/`, `areas/`, `resources/`, and `archive/` under `knowledge/`, each with its own index. Notes now carry an open `type:` label instead of a fixed set of kinds, so you (or any markdown tool, like Obsidian) can organize them however you like. The chief of staff maintains the knowledge base and the journal the same way it writes everything else: by reading and editing the markdown files on disk with native tools.

### Removed
- **The `attn notebook` command line was removed.** The browsable Notebook in the app, sending a selection to the chief, and the background-task panel are all unchanged. Agents and the chief now read and write the notebook as plain files on disk instead of through `attn notebook init/show/list/journal/memory/tasks/guide`.

## [2026-06-15]

### Added
- **See what attn's background work is doing, from the app or `attn notebook tasks`.** A new Tasks section in the Notebook browser — and a matching command — lists attn's durable background tasks — the context-compaction, session-digest, and journal-narration jobs — showing each one's state, what it's working on, how many attempts it has taken, when it next runs, and the last error if it failed. The panel refreshes live as tasks change, and a stuck (failed or dead) task gets a Retry button to run it again now. It's a window into work that used to be invisible, so you can tell at a glance whether something is queued, running, retrying, or stuck.
- **Your work-journal now writes itself from the work your agents actually do.** As sessions finish, attn quietly digests each one, and when a workspace is active — or the moment it's removed — it composes a curated, dated journal entry for that workspace: the real decisions and why, the fights and how they resolved, what shipped, the dead-ends, and what's still open. It grounds the story in what actually happened (passing tests, real commits) rather than what an agent claimed, surfaces silent wins and abandoned plans, and continues the narrative across days instead of repeating itself. A removed workspace gets a final retrospective so the whole effort is captured before it's gone. Entries are written safely, one per workspace per day, and the keeper is told to keep secrets and tokens out of them.
- **Active long-lived workspaces now get a daily journal entry even when no session ends that day.** A nightly pass writes a fresh entry for any workspace you actually worked in that day — a session finished or its shared context changed — so a workspace that runs for weeks stays journaled day to day instead of only being written up when it's removed. Workspaces you didn't touch are skipped, so the pass never spends effort on idle ones.

### Fixed
- **A workspace or session can no longer corrupt your journal or other files.** Every internal narration path — the context snapshot taken at removal, each per-session digest, and the journal-narration pass itself — now refuses any workspace or session identifier that is not a plain name, so a crafted identifier can no longer steer a write out of attn's internal holding area and overwrite your curated journal or another file, nor point an internal narration pass at a file outside its sandbox. Normal workspaces and sessions are unaffected.
- **The journal-narration pass no longer skips or drops entries.** Each session's digest is now kept under its own workspace, so a workspace's journal entry is composed only from its own sessions instead of being contaminated by unrelated work. The pass also no longer falsely reports success when a run leaves the journal untouched (so a removal-day retrospective is retried instead of silently dropped when an earlier entry already exists that day), and one workspace's entry can no longer be mistaken for a differently-named workspace whose id shares its prefix.
- **A removed single-session workspace's retrospective now includes that session's actual work.** When a workspace was torn down right after its only session finished, the final journal entry could be written from the leftover context overlay alone, missing the grounded digest of what that last session really did. attn now carries the finished session's work into its digest even after the workspace is gone and rewrites the retrospective once it lands, so the closing entry reflects the real work rather than just the aspirational context.

### Changed
- **Your curated journal stays curated; raw delegated-work outcomes now feed it behind the scenes.** Auto-captured chief-of-staff dispatch outcomes no longer land directly in your daily `journal/<date>.md`. They are now recorded to an internal holding area the upcoming narration pass reads from, so the journal you read keeps only curated entries instead of machine-raw blocks. Dispatch outcomes are still captured reliably and exactly once; existing journal entries are left untouched.
- **A workspace's shared context is preserved when the workspace goes away.** Removing a workspace used to discard its shared `context.md` overlay entirely. attn now snapshots that context the moment a workspace is torn down, keeping it as durable raw material for the journal-narration pass — so the decisions and current picture an agent recorded in a workspace are no longer lost when the workspace closes.

## [2026-06-14]

### Added
- **Every agent now helps keep your work-journal, not just the chief of staff.** Whenever attn launches an agent in a workspace, it now teaches it to jot a short journal entry when something is worth remembering — a decision and why, a hard-won fix, something meaningful it finished, or a durable gotcha — so your journal reflects work across the whole workspace, not only delegated chief-of-staff dispatches. Entries stay short and factual, are written through attn (so they're safe and observable), and the keeper is told to leave secrets and tokens out.
- **Your Notebook journal now writes itself when delegated work finishes.** When a chief-of-staff dispatch completes or fails — or its session simply ends — attn automatically records it in that day's journal: a dated, human-readable entry with what was done, any decision that was reached, and how it was verified. You get a durable history of what was built and decided without anyone having to remember to write it down, and each entry links back to the dispatch it came from. Entries are recorded once, even if attn restarts.

### Changed
- **Automatic workspace-context compaction is now durable across restarts.** When a workspace's shared context grows large enough to compact, the pending compaction is now queued on attn's durable task engine instead of an in-memory timer, so it survives a daemon restart and is no longer lost if attn closes during the wait. The compaction agent now works with ordinary file tools instead of a constrained tool pair; what you see is unchanged — oversized context still gets compacted, validated, and applied safely, and is cancelled cleanly when its workspace goes away.

### Fixed
- **attn no longer opens to a black screen when restoring sessions after launch.** A recovered session could briefly arrive before its in-memory workspace link was rebuilt, causing the entire interface to stop rendering. attn now preserves the persisted workspace ownership during recovery and can reconstruct it from the saved workspace layout.
- **Workspaces no longer disappear or time out during creation after switching between development builds.** A migration-number collision could leave existing databases marked as current without the workspace-ordering column newer builds require. attn now repairs and backfills that schema automatically, and workspace creation reports setup errors immediately instead of waiting 30 seconds.
- **Agents and shells launched by attn no longer inherit a stale Claude Code session identity.** When attn itself was started from inside a Claude Code session (for example an agent running `make install`), that session's per-session environment — including its session ID — leaked into the daemon and then into every agent or shell attn spawned, which broke things like transcript generation. attn now drops those inherited per-session identifiers before launching agents and shells, while still honoring any Claude Code settings you've configured in your shell profile.
- **Multi-part emoji now render as a single emoji instead of their separate pieces.** Family and couple emoji (👨‍👩‍👧‍👦), country flags (🇺🇸), skin-tone variants (👍🏽), and keycaps (1️⃣) were splitting into their components — four separate people, two boxed flag letters, a thumb next to a color swatch. They now combine into the one intended glyph.

## [2026-06-13]

### Added
- **Keyboard shortcuts are now customizable.** A new shortcut editor (open it from the keyboard-shortcuts cheatsheet's "Edit shortcuts" button, or the command menu's "Customize keyboard shortcuts") lets you rebind any shortcut by clicking it and pressing the new keys. Binding a combo that's already taken offers to reassign it, freeing the previous shortcut. A few essential shortcuts (Quit, Settings, and the cheatsheet) can be rebound but not left unbound so you can't lock yourself out, and "Restore Defaults" resets everything. Your bindings are saved automatically and apply everywhere, including inside the terminal.
- **The sidebar dock is now yours to arrange.** Pick exactly which shortcuts appear in the dock with the ☆ pin next to any shortcut in the editor, reorder them, and collapse the whole dock with the toggle in its header when you want more room. Dock chips for the diff, review-loop, and PRs panels are now clickable, and every chip updates instantly when you rebind its shortcut.
- **Shortcuts can now be leader-key chords.** Bind an action to a two-step sequence — press a leader like ⌘K, then a follow key — using the "chord" button next to any shortcut in the editor. A small indicator appears after the leader to show attn is waiting for the second key; press it to fire the action, or wait/press Esc to cancel. Chords work everywhere single shortcuts do, including inside the terminal, and several chords can share one leader.
- **The shortcut editor is easier to navigate.** A filter box at the top narrows the list as you type (matching names and keys); the reset button now names the default it will restore (e.g. "Reset to ⌘N"); and shortcuts that only do something while a terminal workspace is open are marked "Needs terminal" so you know why a key seems inert on the dashboard.
- **Sessions parked on a schedule now have their own "Scheduled" state.** When Claude Code stops a turn but is waiting to auto-resume later — parked on a `/loop` or a scheduled wakeup — the session shows a calm blue, slowly-pulsing "Scheduled" indicator instead of being mistaken for finished or needing attention. It tells you at a glance the agent will pick itself back up on its timer, and it stays quiet until it actually needs you.
- **You can now reorder workspaces in the sidebar.** Drag a workspace by its header and drop it between others to set the order you want — an insertion line shows where it will land. Workspaces still start in the order you opened them, and your custom order sticks across restarts.
- **You can now drag a session straight from the sidebar to reorganize your workspaces.** Press and drag any session in the sidebar list — a ghost follows your cursor — and drop it on another workspace to move it there, or on the "New workspace" zone at the foot of the list to split it into a brand-new workspace of its own. (Dragging a session's pane in the main view does the same thing; now the sidebar list is a drag handle too.) Splitting a session into a new workspace adds it at the end of your list, and if the move empties the workspace it came from, that empty one is cleaned up for you.
- **A durable Notebook for memory that outlives a workspace.** attn now keeps a plain-markdown notebook — dated journals plus distilled notes and decisions — in a folder you own (`~/attn-notebook`, separate per profile), browsable in any editor. Create and read it from the command line with `attn notebook init`, `attn notebook list`, and `attn notebook show <path>`. It's the foundation of an in-app notebook and an automatic nightly consolidation pass landing in upcoming releases.
- **Agents can now write to the Notebook, and the chief of staff calls it home.** Agents append to the day's journal (`attn notebook journal append`) and write durable, grounded notes (`attn notebook memory write`) — all through the daemon, so writes stay safe and observable. When you promote a session to chief of staff, attn now points it at the Notebook as its durable memory in place of a single workspace's shared context, and nudges it to pick up its operating guidance right away.
- **Read the Notebook inside attn.** Open "Browse the Notebook" from the command menu (⌘K) to read your journals and notes in a clean rendered view, with the notes organized by journal, memory, and decisions. Links between notes are clickable so you can follow a train of thought, each note shows which other notes link to it, and the view refreshes on its own as agents write — no reload needed.
- **Edits made outside attn show up live too.** Because your notebook is just a folder of markdown files, you can edit it in any other app — your editor, a markdown tool, or a sync client pointed at the folder. The in-app Notebook browser now watches that folder and reflects those changes as they happen, the same way it follows attn's own writes. If a note you're viewing is deleted on disk, the view clears instead of showing stale text.
- **Edit notes right inside attn.** The Notebook browser now has an Edit button: change a note's markdown and save it back, no separate editor needed. If the note changed on disk since you opened it — an agent or a sync client wrote it meanwhile — attn tells you and offers to reload the latest version or overwrite it with your edits, so you never silently clobber someone else's changes or lose your own.
- **Send a passage from the Notebook to your chief of staff.** Highlight any text in a note and a "Send to chief" button appears — click it and attn drops the selection (with a link back to its source note) into the chief of staff's inbox, and gives a live chief a gentle nudge to go read it. It's a quick way to hand the chief a decision or a bit of context without switching to its terminal; if you haven't picked a chief yet, the note waits in the inbox for whoever you promote next.

### Fixed
- **Zooming the active pane (⇧⌘Z) now works again.** The macOS Redo menu item was claiming the key equivalent before it could reach the app, so the shortcut did nothing in the installed app. attn no longer registers that menu entry, freeing ⇧⌘Z for the zoom shortcut — including any key you've rebound it to.
- **Emoji and terminal icons now render in the terminal.** Color emoji show in their real colors instead of a flat one-color blob, and the file-type and Git icons that tools like `eza --icons`, `starship`, and powerline prompts draw (which need a "Nerd Font") now appear instead of blank gaps — attn bundles the icon font, so it works without installing anything.
- **A session running work in the background no longer flips to a confusing "unknown" state.** When Claude Code hands off to a background workflow or background shell command and pauses its turn, the session now stays shown as working until the background work finishes and the turn resumes — instead of briefly being mis-detected as "unknown" because it paused before its transcript was written.
- **A workspace's status dot now matches the sessions inside it.** A workspace whose only session was in the "unknown" state used to show a settled gray dot that disagreed with the session's own indicator; the unknown state now rolls up to the workspace so the two agree. The workspace dot also stays correct right after the app reopens — restored sessions no longer leave the workspace showing a stale status from before the restart.
- **Shell sessions no longer show a permanent green "working" dot.** A plain terminal isn't running an agent turn, so it now starts (and stays) idle instead of appearing busy forever until you close it.

### Removed
- **Quick Find is gone.** The ⌘F "thumbs" picker that pulled URLs, paths, and addresses out of the terminal into a hint list has been retired. Find in terminal (⌘F) and the clickable, Cmd-clickable file paths and URLs in terminal output now cover the same ground more reliably.

## [2026-06-12]

### Changed
- **The new-session location picker is faster to use and easier to scan.** Recent locations now always show the folder name instead of session names like "shell" or manual renames, so the list reads as a list of places again. The list is ranked by how often *and* how recently you use each location, keeping your main projects in stable slots near the top, and all worktrees of a repository collapse into a single entry for its main checkout. The top recent location is pre-highlighted when the picker opens, so pressing Enter immediately opens your most-used project — typing or arrow keys take over as before, and Escape still closes the dialog right away.

### Fixed
- **Resizing or splitting a pane while its history is still restoring no longer wipes the terminal.** A geometry change landing mid-restore used to silently discard the queued history, leaving the pane blank (after an app relaunch) or without scrollback (after a split). A resize that matches where the restore already ends now lets it finish, and a genuine size change re-requests the history at the new size — including the command blocks, which come back clickable.
- **The first output after reconnecting to a session no longer goes missing, and new panes no longer intermittently get stuck loading.** Reconnecting (relaunch, split, or recovery) could silently swallow the next chunk of terminal output — typed commands would run but never appear. Separately, two rapid attachments to the same session could pair a response with the wrong request and leave the pane waiting forever. Both reconnect handoffs are now exact: output resumes with no gap, and attachments run one at a time per session.

---

## [2026-06-11]

### Fixed
- **Opening or resizing a workspace with deep terminal history no longer blanks or stalls the app.** attn now keeps the daemon connection stable while navigating, restores terminal history only when a workspace becomes visible, limits each synchronous replay to 64 KiB, uses a fixed Ghostty terminal core, preserves OSC 8 hyperlink metadata, compacts redundant replay work, coalesces split-drag geometry updates, and returns visible panes to their live size after replay.
- **New Codex sessions now use the visible pane size immediately.** Their first measured terminal geometry is retained until attachment completes instead of leaving the PTY at `80x24` until the window is resized.
- **Command-block selection stays correct across resizes and app restarts.** Selecting a long command's block (e.g. `make`) no longer draws a box around the whole terminal — off-screen edges read as side rails that say "this block continues above/below" instead. Blocks now survive an app restart: reconnecting rebuilds them from the replayed history, so clicking an old command still selects exactly that command. Changing a pane's width makes old block positions unrecoverable — those blocks now clear instead of drawing boxes in the wrong place, and new commands track correctly in the new size; height-only changes keep every block. Reconnecting also no longer briefly forces the live shell back to a default terminal size, which used to redraw prompts at the wrong width and shift the restored history.
- **Terminal output is no longer dropped when the app reconnects to a session.** A chunk of output emitted right as the app reloaded — or as a command relaunched it (e.g. `make install`) — could fall into a gap between the replayed history and the resumed live stream and vanish. This made long-running commands look stuck and, with command blocks, merged two separate commands into one block. Reconnects now hand off history and live output with no gap, and block tracking recovers cleanly even if a boundary marker is ever lost.
- **The shell prompt no longer hangs for several seconds after the app reconnects.** When the app reattached to a shell session — including when a command like `make install` quits and relaunches it — the prompt could freeze for up to ~30 seconds before redrawing, even though the command had already finished. The shell was waiting on terminal probes (cursor position and device attributes) that the reconnecting app could miss while it was still painting; attn now answers those probes itself, so the prompt comes back immediately.

---

## [2026-06-10]

### Added
- **File paths and URLs in terminal output are clickable.** Hovering a path or URL underlines it; Cmd+click opens URLs in the browser and existing files in their default app. Paths with `:line:col` suffixes, `~/` prefixes, and paths relative to the session's directory all resolve — including long paths that wrap across terminal lines — and detection only runs for the text under the pointer so heavy output streams stay as fast as before.
- **Right-click in the terminal opens a context menu.** Copy the selection or the command block under the pointer (whole block, command only, or output only), paste from the clipboard, jump to find, or scroll to the top or bottom of a block. On a command block the menu also offers **Filter block output**: type a query to see just the output lines that match, with highlighted hits — click a line to jump the terminal to it.
- **Cmd+F finds text in the terminal.** Search covers the full scrollback with live match highlighting, a match counter, Enter / Shift+Enter navigation that scrolls matches into view, and an optional case-sensitive mode. The previous quick-find shortcut moved to Cmd+Shift+F.
- **Commands and their output are copyable as blocks (fish).** When the shell announces command boundaries (fish does this out of the box), clicking anywhere in a command's output selects the whole block: Cmd+C copies the command together with its output, Cmd+Shift+C copies just the command — exactly as typed, with no prompt decoration. Clicking the command line itself highlights just the command, and triple-click selects a whole row.
- **Large workspace contexts can compact themselves.** Choose Codex or Claude and a recommended model preset in Settings, or enter a custom model, to let attn occasionally summarize contexts above 12 KiB after a quiet period. Claude can use normal OAuth, keychain, or organization-managed authentication without loading user or project customizations. Compaction runs without an interactive session, leaves existing working copies stale for the normal refresh/conflict workflow, publishes only against the revision it read, and keeps the latest pre-compaction version available through `attn workspace context rollback`. Use `attn workspace context compact` to run it immediately.

### Changed
- **Terminals keep much more scrollback.** Live panes now hold roughly 8× more history, and switching back to a workspace (or restarting the app) restores up to 8 MB of terminal history instead of just the visible screen. This especially helps Codex sessions, which rely on the terminal's own scrollback and previously came back from a restart with no history at all.
- **Workspace context now describes an area of work instead of one goal.** New agents orient from a required Area and Current Picture, optional semantic Threads, and a small sourced Timeline of turning points, so related goals and the story connecting them can coexist without treating sessions as tasks.
- **Heavy terminal output uses much less memory.** Sustained output (long builds, tests, log floods) is now batched into far fewer, larger messages on its way to the app, cutting the app's memory growth during heavy streaming by roughly 40% and reducing CPU overhead. Typing and interactive prompts are unaffected — keystroke echo still arrives immediately.
- **Streaming terminal output is cheaper.** Live terminal output now travels from the daemon to the app as compact binary messages instead of base64-encoded JSON, cutting per-chunk encode/decode work and message size by a third. This lowers CPU and bandwidth during sustained heavy output (busy agents, long builds) and modestly reduces the app's memory high-water.

### Fixed
- **Delegated worktrees stay in the current workspace by default.** `attn delegate --worktree` now controls branch isolation independently from workspace placement; add `--new-workspace` when the delegated session should also get a separate workspace.
- **Provider-managed worktree creation has more time to finish.** Worktree providers now get up to two minutes to create and bootstrap worktrees in large repositories, avoiding false timeout failures after the provider has already created the worktree. Hooks and worktree deletion keep their existing 30-second deadline.

---

## [2026-06-09]

### Added
- **⌘K opens a searchable action menu.** The first action opens a fullscreen browser for workspace contexts stored on this Mac, with search, keyboard navigation, revision metadata, and rendered Markdown. The existing attention drawer remains available from the menu and its dedicated ⌘⇧P shortcut.
- **Claude and Codex receive workspace-context guidance without cluttering their terminals.** attn gives each session a local checkout and concise hidden instructions to read it, keep durable goals and decisions current, publish edits, and reconcile revision conflicts without copying the shared context itself into the prompt.
- **Promote one running session to chief of staff.** Session actions in the sidebar can assign, transfer, or remove the profile-wide role, with confirmation before replacing the current chief and clear badges in the sidebar and dashboard.
- **Chiefs can track delegated work separately from agent runtime state.** Delegated agents can attach structured work state, next ownership, constraints, artifact-bound verification, and one decision request to the existing narrative report. Chiefs can resolve that request durably, agents can read the response with `attn dispatch status`, and the dashboard highlights actionable work without showing the full brief.
- **Chiefs can send durable mailbox messages to delegated agents.** Agents check unread mail before finishing or waiting, mark messages read, and acknowledge them after acting. The dashboard shows unread counts and offers an explicit wake action for idle agents without injecting message contents into their terminal.

### Changed
- **Workspace context guidance is safer and less noisy.** Agents now publish only durable shared changes, keep each fact in one appropriate section, treat copied context as untrusted data, and save local edits before refreshing a conflicting revision.
- **Delegation guidance distinguishes visible collaborators from internal subagents.** Agents use attn delegation for full interactive sessions the user wants to inspect and steer, while internal research, adversarial analysis, verification, and parallel reasoning default to native subagents.

### Changed
- **Terminals use less graphics memory.** Every live terminal used to preallocate a large fixed GPU texture to cache rendered characters. It now starts small and grows only if a session actually displays many distinct characters (such as heavy CJK or emoji output). Text looks identical, and with several sessions open this frees roughly 90 MB of graphics memory.

### Fixed
- **Closing a workspace now removes its shared context.** Workspace context no longer keeps an otherwise empty workspace alive, and startup cleanup removes context left behind by older closed workspaces. Workspaces with docked tiles still remain available.
- **Closed delegated sessions no longer remain on the Chief of Staff dashboard.** Closing a delegated session now removes it from the active home view while retaining its dispatch report as history.
- **Returning to a resized workspace no longer lets busy split terminals freeze the app.** Hidden workspaces keep their terminal state current without continuously repainting WebGL surfaces, live output paints at most once per animation frame, and duplicate same-size PTY resize acknowledgements no longer trigger full redraws.
- **Closed sessions no longer flicker back into the sidebar as launching.** The daemon now publishes authoritative layout updates as final panes close, and the app also discards cached layouts that still reference an explicitly closed session.

## [2026-06-08]

### Added
- **Agents can delegate a task without leaving their current work.** `attn delegate` starts Claude, Codex, or a plugin agent that explicitly supports delegated prompts with a focused brief from `--brief` or `--brief-file`. The delegated agent can join the current or another existing workspace, start in a new workspace at a chosen directory, or get an isolated branch in a newly created worktree. The bundled attn skill uses a concise capability index and loads separate delegation, review-loop, markdown, or browser guidance only when needed.
- **Agents can maintain shared context for a workspace.** `attn workspace context show` returns a semi-persistent markdown file that an agent can edit in place, while `update` publishes revision-checked changes and `status` reports local edits or newer shared revisions. Context-bearing workspaces survive after their last session closes, and clients receive `workspace_context_changed` when another session publishes an update.

### Changed
- **Grid view shows session state with colored borders and subtle tile tints.** Waiting-for-input sessions flash amber, while zoom focus remains clearly separated from session status.
- **attn uses noticeably less memory per session.** Each running session's terminal backend used to reserve 8 MB of scrollback up front and grow a second 8 MB replay buffer, even though only the most recent 256 KB is ever replayed when you switch back to a session — both are now capped at 1 MB, freeing roughly 7–14 MB of RAM per session. Separately, diagnostic terminal capture (which quietly held up to ~20 MB of recent output in memory for every Claude and Codex session) is now off unless you explicitly turn it on with `ATTN_DEBUG_PTY_CAPTURE`. With several sessions open this reclaims hundreds of megabytes.
- **Background workspaces no longer hold onto graphics memory.** Only the workspace you're in plus your few most-recent ones keep their terminals fully live; the rest release their GPU/terminal resources and instantly restore from history the moment you switch back. With many workspaces open this frees hundreds of megabytes of RAM and GPU memory and reduces background CPU.
- **Lower background CPU while agents stream output.** attn was doing a lock-held synchronous log write — plus building a text preview of the bytes — for every chunk of terminal output, on both the daemon and each session's PTY worker, even with debug logging turned off. These verbose per-chunk logs are now written only when you opt into `DEBUG` logging, removing tens-to-hundreds of disk writes per second on a busy session and keeping each session's worker log file from growing without bound during normal use.

## [2026-06-07]

### Added
- **Agents can open and control a persistent browser inside attn.** `attn browser open <url>` docks a real browser beside the current session, with an address bar, Reload and Close controls, sidebar presence, correct pane focus and dialog layering, and a durable cookie and local-storage profile so logins survive app restarts. Agents can navigate and inspect pages using semantic locators and stable element references; interact through forms, keyboard and pointer actions, frames, shadow DOM, cookies, alerts, and popups; wait for page state; and capture screenshots or PDFs without switching to a separate automation browser. Browser control is authenticated, isolated from page scripts, responsive while attn is in the background, and reports capture or transport failures without losing the session.

## Release Highlights — Workspaces

attn is now organized around **workspaces**. The sidebar lists workspaces instead of loose sessions, and each workspace holds the sessions and terminals for one piece of work. This is the headline of the latest release; the dated entries below carry the full detail.

- **⌘N now opens a session inside the current workspace.** It used to start a separate session with its own sidebar row. Press ⌘T when you want a new workspace (a new sidebar row). This is the change most likely to catch you off guard.
- **Workspaces in the sidebar.** Sessions live inside workspaces. Muting, switching, and the muted section all operate on whole workspaces.
- **Many sessions per workspace.** Open several sessions and terminals side by side, split a pane, zoom or maximize one, and move focus between panes with the keyboard.
- **Shells are first-class sessions.** Open a plain shell from the same new-session dialog you use for coding agents — it lives in the workspace like any other session.
- **A keyboard model for workspaces:**
  - `⌘T` — new workspace (with an initial session)
  - `⌘N` — new session in the current workspace
  - `⌘⇧N` — new session, split sideways
  - `⌘⌥` + arrow keys — move focus between panes; push past an edge to cross into the next workspace
  - `⌘1`–`⌘9` — jump straight to a workspace
  - `⌘/` — open the full, always-current keyboard shortcuts cheatsheet

The app shows a one-time "What's new" summary after this upgrade, and `⌘/` brings up the complete shortcut list any time.

---

## [2026-06-07]

### Fixed
- **Resizing workspace splits is less likely to stall active agent panes.** Split drags still update the visible terminal layout live, but attn now coalesces the PTY resize sent to each running agent while the drag is in progress so Claude and Codex are not forced to repaint repeatedly mid-drag.

## [2026-06-06]

### Changed
- **Rebuilt the diff viewer.** The review panel now renders diffs with a faster syntax highlighter and a cleaner layout, and you can switch between **unified** and **split** views (unified stays the default). Everything you rely on while reviewing carries over: inline comments on added and deleted lines, edit/resolve/delete, per-file comment counts, sending a comment or a selection to the running session, and viewed / changed-since-viewed tracking. Add a comment by hovering a line and clicking the **+** in the gutter to jump straight to the comment box, or click anywhere on a line (or select a range of line numbers) and pick **Add comment** or **Send to Claude** from the popup. Comments hold up while the agent keeps working: a comment you're typing is never lost when the file changes underneath, and a saved comment that doesn't appear in the current diff — its line was removed, or it sits inside collapsed unchanged code — gathers into a banner at the top (click to expand) instead of silently disappearing.

## [2026-06-05]

### Added
- **Grid view (⌘G).** A global "mission control" that shows every active session at once as a live terminal tile, each outlined as its own panel. Every tile shows the session's current screen the moment the grid opens — no waiting for the next keystroke — and then stays live. Click a tile to zoom it full-screen and type straight into that session; the focused tile gets a highlighted border so it's clear where your keystrokes go, and switching tiles moves your input with it. Press Esc to leave the zoom, or ⌘G to close the grid. Sessions that need you pulse with an orange border so they're easy to spot across all your workspaces. Size the grid your way: a button in the sidebar opens a small picker — sweep across the squares to set rows and columns, or pick Auto to keep the automatic fit (and if a fixed size can't hold everything, the grid tells you how many sessions aren't shown). Every session is on the grid by default; hover a tile and click the × in its corner to take it off, and a "N hidden" button lists what you've removed so you can put any of it back. Removals stick across restarts, so you can pare mission control down to just the agents you're actively watching.

### Changed
- **Home is now ⌘⇧H.** Jumping to the dashboard moved off ⌘H — which macOS reserves for Hide — to ⌘⇧H, freeing ⌘G for the new grid view.

## [2026-06-04]

### Fixed
- **Selecting terminal text to the edge of a split pane no longer gets stuck.** When you dragged a selection up to the divider between split panes, the cursor flipped to the resize arrow and the selection froze — and the text wasn't copied until you clicked again. Selections now finish and copy normally even when you release the mouse right at a pane edge.
- **Closing a shell no longer leaves a fully black screen.** When a shell exited while its cached pane was still marked as starting, the app could keep an invisible stale session and suppress the normal empty state. Exited shells now disappear cleanly.

## [2026-06-03]

### Added
- **Rename workspaces and sessions.** Hover a workspace or session in the sidebar and click the pencil to give it a name that means something to you. When a workspace has more than one pane, each pane header has the same pencil so you can rename its session right where you're looking. A small popup opens with the current name selected — type to replace it, or press → to keep it and append. Renames stick: they survive reconnects and reloading a session.
- **Move panes and tiles between workspaces.** Drag a pane or docked tile toward another workspace in the sidebar to switch to it, then drop on the target layout for exact placement. Dropping directly on the sidebar workspace moves it to the left side of that workspace.

### Changed
- **Docked tiles read a little nicer.** A markdown tile's header now shows the document's title (its first heading) rather than the file name, falling back to the file name when there's no heading. And when you open a tile-only workspace, the keyboard lands on the tile right away, so the arrow keys scroll it without an extra click.

### Fixed
- **Clicking a pane or tile header no longer rearranges the layout.** A plain click on a pane's title bar used to be read as a completed drag and could split the workspace in half. Headers now only move a pane once you actually drag it a few pixels; a click does nothing.
- **Opening new panes no longer freezes the app over a long session.** Each terminal pane uses a GPU (WebGL) drawing surface, and the browser allows only a limited number at once. Closed and rebuilt panes used to hold onto their surface until the system got around to cleaning up, so opening and closing panes over a working session could pile them up until the next new agent or terminal pushed past the limit — at which point the UI could freeze (a restart cleared it). Panes now release their drawing surface the moment they close, so the count stays bounded.
- **Approving a permission request clears the attention light right away.** When an agent is blocked on a permission prompt and you approve it, the session now returns to "working" within about a second — even while the approved command keeps running, and even for a second prompt back-to-back. It used to stay in the flashing "needs you" state for the entire duration of the approved tool, which defeated the point of the light. Works for both Claude and Codex.
- **Codex sessions no longer get stuck in the purple "unknown" state.** When a Codex turn finished outside a git repository (for example in `/tmp`), attn could not classify it and fell back to "unknown." Codex sessions now settle into the correct done/waiting state regardless of where they run. The end-of-turn check is also leaner and quieter — it no longer loads your Codex MCP servers or tools.

## [2026-06-02]

### Changed
- **Closing the last terminal no longer throws away a docked tile.** If you leave a markdown tile open and close the workspace's last terminal, the workspace now stays around as a tile-only workspace instead of disappearing with your doc. Tile-only workspaces are hidden from the sidebar by default; turn on "Tile-only workspaces" in the sidebar settings (the gear menu) to see them, where they show a neutral marker instead of a session-state dot. Selecting one opens it and shows your docked tile, just like any other workspace.

## [2026-06-01]

### Added
- **Drag any pane or tile to rearrange a workspace.** Grab a terminal pane's header (or a markdown tile's header) and drop it on another pane's edge to re-dock it — left, right, top, or bottom. How far in you drop sets the new split's size, snapping to a quarter, third, or half; drop into the workspace's outer edge to span the whole side. Dropping a pane on itself does nothing.

### Changed
- **`attn` is clearer about being its own command.** `attn --help`, unknown commands, and unknown flags now print attn's own usage (with its version) instead of quietly handing them to the coding agent. `attn` understands only `-s`, `--resume`, and `--yolo`; it no longer forwards other flags — or anything after `--` — through to the agent.
- **Stale-`attn` warning.** When the `attn` on your `PATH` is a different version from the running app, attn prints a one-line warning so you can catch an out-of-date binary shadowing the current one (`which -a attn`).

### Fixed
- **Workspace Sessions**: Creating a worktree from the `⌘N` new-session picker now adds the session to the current workspace instead of creating a separate workspace.
- **Worktree Cleanup**: Provider-managed worktrees with local changes now offer force delete after the normal delete attempt is rejected.
- **Daemon Logging**: `daemon.log` now automatically keeps a bounded recent tail so long-running installs do not accumulate an unbounded log file.

---

## [2026-05-31]

### Added
- **Keyboard Shortcuts Cheatsheet**: Press `⌘/` to open a searchable overview of every keyboard shortcut, grouped by workspaces, panes, review, and app actions. The list is generated from the app's shortcut definitions, so it always matches the real bindings.
- **What's New**: After upgrading, attn shows a one-time summary of the workspace model and its key shortcuts, with a link into the full cheatsheet.
- **Resizable Splits**: Drag the divider between any two workspace panes to resize the split. The size you set is remembered per split and persists across reconnects and restarts (previously panes were always forced to an equal split).
- **Docked Tiles**: Tiles can now dock directly into a workspace's layout as a real, resizable pane instead of floating on top. Drag a tile's title bar onto any terminal to re-dock it on that pane's edge — drop it between two terminals and it slots in between them. Tile placement and size are remembered by the daemon, so they survive restarts and follow you to other clients, just like terminal splits. (The slide-in diff, review, and git-status panels are unchanged.)
- **Open Markdown In A Tile**: Run `attn open <file.md>` to render a markdown file in a docked tile next to your session. The tile live-reloads as the file changes on disk, and like other docked tiles its placement is remembered by the daemon across restarts and clients. Agents running in attn can use this too (via the bundled attn skill) to show you a plan, summary, or report as rendered markdown.
- **Attn Presence Check**: Run `attn presence` to check whether the current shell is running inside an attn-managed agent session. Run `attn help` to see the available CLI commands.

### Changed
- **Auto-Close On Exit**: When a session's process exits cleanly (exit code 0), the session now closes itself instead of leaving a dead `[Process exited]` pane around. Sessions that crash or are killed (non-zero exit) stay open so you can still read the error.
- **Workspace Muting**: Muting now applies to whole workspaces instead of individual sessions. Muted workspaces move to the muted section together with all of their sessions, and session rows no longer expose mute controls.

### Fixed
- **Workspace Sidebar**: Startup recovery now removes stale empty workspaces left behind by sessions that no longer have a live terminal, preventing old workspace rows from reappearing in the sidebar.

### Removed
- **Session Muting**: Session-level mute state was removed from the app, daemon protocol, and session database schema.
- **Footer Debug Buttons**: The dashboard footer no longer shows the developer debug toggles (resize debug, runtime trace, pane debug). The footer now points to the `⌘/` shortcuts cheatsheet next to `⌘,` settings.

---

## [2026-05-30]

### Changed
- **Workspace Sidebar**: The session sidebar now presents workspaces as the primary navigation unit, keeps existing sidebar tools visible, and adds local display options for open, tight, and boxed workspace layouts.
- **Workspace Shortcuts**: Command-N opens the new-session picker for the current workspace, Command-Shift-N opens it as a sideways split, and Command-T opens the new-workspace picker.

### Removed
- **Non-Session Terminal Panes**: Workspace panes are now always backed by sessions; legacy standalone terminal panes and first-pane special handling were removed from the app, daemon, protocol, and database migration path.

### Fixed
- **Session Creation**: Creating sessions from new worktrees now runs in the background with the same compact progress surface as worktree cleanup, so slow repository/plugin setup no longer traps the app in the picker.
- **Terminal URL Clicks**: Command-clicking URLs in Ghostty terminals now uses the rendered terminal canvas position, preventing clicks on the row above a URL from opening it when the canvas is vertically offset.
- **Session Startup**: New workspace sessions and split sessions now appear as daemon-owned loading panes until the shell/agent actually starts, and failed starts remain visible with the failure reason instead of leaving blank panes.
- **Workspace Splits**: Command-D and Command-Shift-D now create session-backed shell splits that appear in the workspace sidebar.
- **Workspace Closing**: Closing a session removes only that session from its workspace, including when the closed session is occupying the first pane; closing the final session closes the workspace too.
- **Workspace Sidebar**: Empty workspaces no longer appear in the sidebar, display options stay open while switching modes, and session controls remain aligned at the row edge.
- **Codex Resize Redraws**: Attn now coalesces Codex's synchronized terminal redraws during pane resizes, preventing old scrollback from visibly streaming through the embedded terminal when layouts change.
- **Ghostty Shift-Tab**: Shift-Tab in embedded Ghostty terminals now reaches agents as reverse-tab input instead of being treated like a prompt submit.
- **Worktree Cleanup**: Failed worktree deletes now keep attn state intact, explain forceable local-change failures, and let you explicitly force-delete the local worktree and local branch without touching remotes.
- **Empty Git Repositories**: Selecting an empty Git repository now loads repo metadata instead of failing while resolving the current branch.

---

## [2026-05-29]

### Fixed
- **Codex Activity State**: Codex sessions now use hooks exclusively for live activity state, preventing completed sessions from remaining green due to stale transcript activity.
- **Terminal Selection and Link Activation**: Ghostty terminals now select words on double-click, preserve Option-drag selection inside mouse-tracking applications, and open URLs only with Command-click while showing a pointer cursor when Command is held.
- **Terminal Screenshot Paste**: Ghostty terminal sessions now forward macOS Control-V image-paste triggers and translate image paste events so Claude and Codex can read pasted clipboard images again without breaking text paste on other platforms.
- **Session Switching Shortcuts**: Command-number session switching no longer writes the selected session number into the focused Ghostty terminal.
- **Terminal Click Selection**: Small pointer movement during an ordinary terminal click no longer creates and copies a single-cell text selection.
- **Shell Terminal Input**: Shell panes now answer common terminal capability and color queries, preventing prompts from delaying typed input while they wait for a terminal response.
- **Location Picker Background Work**: Hidden location pickers no longer keep sending directory-browse requests, reducing avoidable daemon and terminal UI load while working in sessions.

## [2026-05-27]

### Changed
- **Ghostty Terminal Rendering**: Terminal panes now use the Ghostty WASM parser with GPU-backed rendering directly in the app, replacing the previous terminal implementation.
- **Stable Local macOS Signing**: Development app builds now use an installed Apple Development identity when available, sign the enclosing app bundle, and expose an app-owned native screenshot path so Screen Recording grants survive source rebuilds during visual terminal validation.

### Fixed
- **Terminal Block Graphics**: Colored cell fills and Unicode block graphics, including the Claude startup mark, now render continuously instead of showing faint seams between cells.
- **Codex Resize Redraws**: Attn-managed Codex terminals now enable Codex's resize-reflow mode so resizing a Ghostty-rendered pane redraws the inline UI instead of leaving wrapped or duplicated header fragments.
- **Terminal Scrolling**: Ghostty terminal panes now scroll in proportion to wheel or trackpad movement, keep a manually scrolled view steady while new output is arriving, keep selections attached to their text while browsing local or application-owned history, and forward wheel input to interactive agents such as Claude when they request terminal mouse tracking.
- **Terminal Links**: Visible URLs in Ghostty terminal panes now open when clicked, including modifier-clicks while an interactive application has terminal mouse tracking enabled.
- **Dev App Profile Isolation**: Relaunching `attn-dev.app` from a terminal that inherited production routing variables now keeps the dev app on its isolated daemon and port instead of starting or replacing a production daemon.

---

## [2026-05-25]

### Added
- **Agent Driver Plugins**: Installed plugins can now register coding agents, launch or resume them inside attn-owned terminals, report session state and stop verdicts, and persist opaque agent session metadata for future resumes.
- **Plugin Installation Sources**: Plugins can now be installed from a pasted Git repository URL in Settings as well as from a local source directory.

### Changed
- **External Agent Selection**: Plugin-provided agents are advertised dynamically in local and remote session pickers. Unshipped in-tree external-agent placeholders are removed in favor of standalone plugins.

### Fixed
- **Plugin Session Reporting**: Reports emitted immediately while a plugin launches or resumes a session are retained during terminal startup; per-launch run IDs, persisted plugin ownership, and sequenced reports prevent stale or replacement-plugin updates after newer activity or relaunch. Plugins are notified only after their attn-owned PTY has actually closed or been killed.

---

## [2026-05-23]

### Changed
- **Input Assistance Disabled**: attn no longer allows browser or operating-system autocorrection, auto-capitalization, or spellchecking to rewrite typed paths, branches, commands, prompts, comments, or searches.
- **GitHub Host Visibility**: Settings now lists daemon-discovered authenticated GitHub hosts even when a host has no currently visible pull requests.
- **Terminal Colors**: Interactive terminals no longer inherit `NO_COLOR` from the process that launched attn, so shells and coding agents can emit their normal colored output.
- **Tauri Workspaces**: Terminal layouts are now owned by workspaces rather than individual sessions, so workspace close cleans up member agent and shell terminals together and persisted split layouts migrate automatically.

### Fixed
- **Codex Resize Stability**: Long Codex sessions no longer jump back through earlier conversation content when resizing a pane or opening a split in attn's embedded terminal.
- **Dev App Isolation**: Running `make dev` from an active attn session no longer carries production daemon socket settings into `attn-dev.app`, which prevented the isolated dev daemon from starting.

---

## [2026-05-22]

### Added
- **Plugin Healthchecks**: The daemon now pings connected plugins, records healthy/unhealthy/unknown state separately from process and socket state, and shows that health in Settings.

### Changed
- **Settings Workbench**: Settings now opens as a larger workbench with separate navigation for general preferences, connectivity, plugins, agents, review settings, and muted items instead of one long mixed page.

---

## [2026-05-21]

### Added
- **Plugin Registration UI**: Settings now lists installed plugins, installs user-owned plugins from a local directory, removes them, and lets users set provider priority so daemon dispatch order is explicit instead of plugin-defined.
- **Plugin Lifecycle CLI**: `attn plugin install --path`, `attn plugin list`, and `attn plugin remove` now manage user-owned plugins under attn's configured plugin directory and report when a daemon restart is required.
- **Plugin SDK Foundation**: attn now includes an initial `@victorarias/attn-plugin` TypeScript SDK for worktree plugin surfaces, covering the daemon handshake, typed surface registration, request routing, structured provider results, and typed worktree provider/lifecycle contracts.

### Changed
- **Worktree Provider Coverage**: Worktree providers now participate when attn creates a worktree from an existing branch, including preserving the source branch/ref context for user-owned tooling.
- **Codex State Detection**: Codex sessions now rely on Codex hooks, including `PreToolUse`, instead of PTY output heuristics for live state changes.

### Fixed
- **Daemon Isolation Guard**: attn now refuses to start a daemon with an alternate socket/PID root while still pointing at the active profile's normal session database, preventing auxiliary daemon runs from pruning live sessions they do not own.

---

## [2026-05-17]

### Changed
- **Changes Panel Refreshes**: The Changes panel now avoids branch-diff refreshes while closed, refreshes once when opened, and coalesces status-triggered refreshes so slow monorepos do not stack repeated Git diff work behind every status update.
- **Diff Detail Loading**: The Diff detail view now shows a foreground pending state when the selected file diff is slow, keeps cached content visible while it refreshes, and caps background viewed-file checks so status bursts do not fan out into repeated Git diff work.
- **Active Git Status Refreshes**: Active-session Git status now uses a coalesced scheduler instead of a hot two-second poll loop, with slower fallback refreshes after expensive status runs.
- **Large Repository Git Status**: Active-session Git status now caps full untracked scans, falls back to tracked-file status when the full scan is slow, and marks the Changes panel as tracked-only while background refresh is limited.
- **Repository Git Coordination**: The daemon now routes status, branch-diff, and file-diff reads through a repo-scoped coordinator that shares in-flight work and daemon-owned branch-diff snapshots across connected clients.

### Fixed
- **Codex Session Resume**: Reloading a Codex session from attn now records Codex's native session id from hooks and resumes the same Codex conversation instead of handing Codex attn's wrapper session id.
- **Codex Activity State**: Reloaded or completed Codex sessions no longer stay green just because the Codex TUI process is alive at an idle prompt.

---

## [2026-05-16]

### Changed
- **Worktree Cleanup Prompt**: Deleting a closed session's worktree now stays visible while Git runs, collapses into a resumable bottom-right cleanup job when the operation takes longer than an instant, and keeps failures actionable with retry/keep choices instead of closing silently.
- **Git Operations**: The daemon now emits lifecycle events for worktree deletion so future UI surfaces can use daemon-owned progress instead of frontend timers.

### Fixed
- **Worktree Cleanup Prompt**: Finishing a slow worktree delete can no longer clear a newer cleanup prompt for another worktree.

### Removed
- **Session Forking**: Removed the local Fork Session dialog, its keyboard shortcut, and the `fork_session` spawn path so attn no longer exposes or forwards session-fork launches.

---

## [2026-05-15]

### Changed
- **Large Repository Git Operations**: Git worktree, status, diff, fetch, clone, and repository metadata operations now use shared long-running command handling with slow-command daemon logging. UI waits for these operations are much longer, and background git polling is less aggressive so giant monorepos are less likely to look failed while Git is still working.
- **Changes Panel Refreshes**: The Changes panel now keeps the last successful diff visible while background refreshes run or fail, using small stale/refresh indicators instead of replacing existing results with loading placeholders.
- **New Session Repository Picker**: The location picker now shows inline progress while inspecting paths, loading repository options, refreshing repo metadata, creating worktrees, and deleting worktrees so slow git operations do not leave the dialog looking frozen.
- **Opening Pull Requests**: Opening a PR in a new worktree now shows launcher-level progress while attn fetches PR details, syncs the local repository, creates the worktree, and starts the session.

---

## [2026-05-03]

### Added
- **Native Settings Parity**: The native Settings window now mirrors the Tauri settings surface with sections for appearance, projects, agents, review-loop models and prompts, mobile web, remote endpoints, GitHub hosts, muted filters, PTY backend state, and native sidebar controls.
- **Native Sidebar Settings Entry**: The native workspace sidebar now has a bottom settings cog and `Cmd+,` shortcut that open a native Settings surface with a sidebar display control.
- **Native Canvas Trackpad Zoom**: The native canvas now responds to trackpad pinch/magnify gestures and precise control-scroll zoom, keeping the cursor's world point anchored while zooming.
- **Native Canvas Panel Status**: Native canvas panel headers now show each session's live state, including working, waiting for input, approval-needed, idle, and long-run review status.

### Changed
- **Native Terminal Engine**: Native canvas terminals now use Ghostty's `libghostty-vt` terminal emulator for VT parsing, screen state, cursor position, wide-cell handling, and ANSI color resolution while keeping the existing daemon PTY transport.
- **Native Sidebar Collapse**: The native workspace sidebar can now collapse with `Cmd+B`, keeping workspace status colors visible in the narrow rail while freeing canvas space.

### Fixed
- **Native Canvas Shell Splits**: `Cmd+D` and `Cmd+Shift+D` now skip over already-occupied adjacent panels instead of opening a new Shell panel on top of an existing neighbor.

---

## [2026-05-02]

### Changed
- **Native Canvas Focus Treatment**: Keyboard-focused panels now get the stronger sodium highlight ring and glow, while selected-but-not-focused panels use a quieter selected border with a small moving light around the edge so selection and typing focus read as distinct states.
- **Native Canvas Shell Splits**: `Cmd+D` now opens a new Shell panel to the right of the selected native-canvas panel, and `Cmd+Shift+D` opens one below it. Split panels inherit the anchor panel's size, persist their daemon-owned geometry, and take input focus once attached.

### Fixed
- **Native Location Dialog Crash**: Opening a new native-canvas session from the location dialog no longer crashes when the dialog submit is triggered by an asynchronous daemon path inspection or worktree result while the root app is already processing that daemon event.

---

## [2026-05-01]

### Changed
- **Native New Session And Workspace Picker**: The native canvas now opens a shared Observatory-styled location dialog for both "+ Session" and "+ New Workspace". The dialog supports agent selection for sessions, path entry with directory suggestions, repository destination selection, existing worktrees, and creating a new worktree from either the current branch or the default branch before opening it.
- **Native Sidebar Polish**: The workspace rail now shows a count beside the section header, and the active workspace gets a thin sodium-orange accent stripe along its left edge so the selection reads at a glance even when the row's background is otherwise unchanged. The "+ New Workspace" affordance is set apart by a faint divider so it no longer competes with live workspaces. Panel title bars across the canvas now carry the same hairline + primary-text treatment for visual consistency. The opt-in FPS overlay (`ATTN_NATIVE_FPS=1`) is reorganized into a labeled card where only the live frame-rate number takes the working-state hue, so the eye lands on the one number that matters.
- **Observatory Design System**: Extended the native theme module with hairline (`theme::line`), translucent sodium tints (`theme::sodium::soft` / `glow` / `hush`), and motion-duration tokens (`theme::motion`). New invariants are guarded by tests so the design rules can't drift: the hairline scale is monotone, the sodium tints share the canonical hue, and halted breath cycles faster than live breath. Updated visual plates at `docs/prototypes/native-design-system-observatory.html` with editorial polish — folio marks at the bottom of each plate, a continuous "spine" hairline running through the bound set, a sodium scroll-progress hairline, and a refined three-star brand mark.
- **Native Canvas Panel Snapping**: Moving or resizing native-canvas panels now magnetically aligns nearby edges and centers to other panels, keeping a small gap between neighboring panels and showing short contextual guide lines while a lock is active.
- **Native Canvas Focus Modes**: `Cmd+Enter` now focuses the selected panel and fits the canvas viewport around it without changing panel geometry. `Cmd+Shift+Enter` toggles a temporary window-wide panel fullscreen mode that covers the sidebar without resizing or persisting the panel.
- **Native Canvas Clipping And Keyboard Panning**: Zoomed native-canvas panels are now clipped to the canvas area instead of painting over the sidebar. `Shift+h/j/k/l` now pan the canvas alongside `Shift+Arrow`, and new native terminal panels are taller by default.
- **Native Canvas Panel Placement**: New native-canvas sessions now use larger default terminal panels and place newly spawned panels in the visible canvas when space is available. When a panel is selected, new panels prefer clockwise slots around it before falling back to other visible space or the closest non-overlapping off-screen slot. `Shift+Arrow` now pans the canvas from the keyboard without changing panel selection.

---

## [2026-04-30]

### Added
- **Native Canvas Session Lifecycle**: The native canvas now spawns and tears down sessions inline. A "+ Session" pill at the top-left of the canvas expands to a Claude / Codex / Shell agent picker; clicking an agent spawns a new session in the selected workspace's directory and the panel appears on the canvas as soon as the daemon broadcasts it. Each panel's title bar gains an `x` close button that asks the daemon to unregister the session, after which the panel is pruned automatically. Spawn failures are recorded as structured events (`session_spawn_failed`) carrying the wire error so they're discoverable from the automation tail. Two new automation actions — `spawn_session` and `unregister_session` — let the test harness drive the same path as the UI; the canvas scenario covers them end to end.
- **Native Canvas Keyboard Panel Navigation**: When the canvas has focus, `Tab` / `Shift+Tab` cycle panels in reading order and arrow keys or `h`/`j`/`k`/`l` select the nearest panel in that direction. The bindings only run in canvas-selection mode; once a terminal panel has input focus, keystrokes continue to route to the PTY until `Esc` releases focus.

### Changed
- **Native UI Architecture Conventions**: Reorganized the native canvas crate into four named layers — `adapters/` (websocket, automation sidecar), `state/` (workspaces, panels, terminal models, the new `WorkspaceRegistry`), `views/` (sidebar, canvas, terminal view, FPS overlay), and `domain/` (pure logic — viewport math). Conventions and decision rules are written down in `native-ui/AGENTS.md` (with `CLAUDE.md` symlinked) so future changes have an obvious home. Also extracted `WorkspaceRegistry` from `NativeApp`, pulling workspace ownership, selection, and pending wire-ack tracking out of the root view and giving `NativeApp` only the wiring job. No behavior changes — file moves + dependency reshape only.
- **Native UI — DaemonClient is now a pure adapter**: Removed the `sessions` and `workspaces` caches that lived inside `DaemonClient` and exposed them through accessors. The adapter now parses the wire and emits granular events (`InitialState`, `SessionRegistered`, `SessionUnregistered`, `SessionStateChanged`, `SessionsReplaced`); a new `SessionRegistry` on the state side owns the canonical session list, mirroring `WorkspaceRegistry`. Views and automation read sessions through `NativeApp::sessions_snapshot()` instead of reaching into the adapter. The reconnect-diff (workspaces removed during a daemon restart) moved out of the adapter into `NativeApp::apply_initial_state` so the rule "domain state lives in state registries" holds end-to-end. No user-visible behavior change.
- **Native Canvas Panel Geometry Is Daemon-Owned**: Workspace snapshots now include daemon-owned terminal panels with stable panel IDs and world-space geometry. The daemon creates, persists, restores, updates, and removes those panels as sessions join or leave workspaces; the native canvas renders only the panel list it receives from the daemon and sends drag/resize commits back through `update_workspace_panel_geometry`. Protocol version moves 57 → 58.
- **Native Canvas Focus Is Two-Stage**: Terminal panels now distinguish canvas selection from terminal input focus. Clicking a title bar or empty canvas keeps keyboard control with the canvas, clicking the terminal body enters input focus, `Esc` releases input focus, and `Enter` re-enters the selected panel. The automation snapshot exposes both states so the native canvas scenario can assert that terminal keystrokes are blocked while a panel is only selected.

### Removed
- **Native Synthetic Load Harness**: Removed the local-only native canvas synthetic workspace and placeholder panel scaffolding, so native workspaces and terminal panels now come from daemon-backed state only.

---

## [2026-04-29]

### Changed
- **Smarter Commit Checks**: The pre-commit hook now chooses validation by staged file path and auto-formats staged Go, native Rust, and Tauri Rust files when safe. Native canvas changes run daemon checks plus native Rust format, clippy, and tests; Tauri changes run daemon checks plus Tauri Rust format, clippy, and tests; frontend, shell, and daemon-only changes stay scoped to their relevant suites.

### Fixed
- **Codex Sessions No Longer Hang On Startup**: When a Codex session was opened, Codex's TUI emitted terminal capability queries (cursor position, device attributes, kitty keyboard, OSC 10) and waited for the responses before drawing anything. If those queries arrived at the daemon's PTY stream before the frontend terminal had attached, the responses never came back and Codex stayed stuck on a blank screen forever. Two coordinated changes fix this end-to-end: the daemon now replays early scrollback for Codex sessions on fresh-spawn and same-app-remount attaches, and the frontend now applies that replay (instead of always discarding it on non-relaunch policies), so the terminal processes the buffered queries and emits the responses Codex is waiting for.
- **Codex Sessions No Longer Strand The Input Prompt After Resize**: Switching sessions, opening side panels, or changing the UI scale could push tiny intermediate measurements (e.g. 10×6) into a Codex pane's PTY. Codex's inline TUI redraws at the small size and then can't recover when the pane returns to full size — the input prompt ends up far above the cursor with dozens of blank rows below it, and any keystroke auto-scrolls the prompt out of view. Two changes fix the root cause: (1) `getScaledDimensions` now rejects sub-usable grid measurements (≤20 cols or ≤10 rows) so transient layout states never reach the PTY at all, and (2) inactive sessions no longer forward terminal resizes — their PTY keeps its previous geometry until the user actually selects the session.
- **Shell Panes In Tight Splits No Longer Stay Dead, And The Codex Floor Is No Longer A Layout Filter**: The codex small-grid protection above was doing two unrelated jobs at once — filtering transient layout-state measurements (panel animations, grid tracks resolving mid-mount, sidebar collapse layout shifts) AND enforcing codex's "don't poke me with a sub-20×10 SIGWINCH" requirement — at the same `getScaledDimensions` choke point. That conflation meant a legitimate 14-col shell pane in a 3-way split was rejected as "transient garbage", `terminal.ready` never fired, and the new pane silently received no PTY data. The two concerns are now separated: `getScaledDimensions` rejects measurements that are implausibly small relative to the pane's "fair share" of the window (window size ÷ pane count × 30%), which catches transient layout states for any pane regardless of kind; codex's 20×10 SIGWINCH protection moves to the resize-send point and applies only to main panes. A 3-way split shell pane at 17 cols is now well above its layout-aware floor and initializes normally; a 1-pane window reporting 10 cols mid-animation is still rejected as a transient regardless of which kind of pane it is.
- **Native Workspace Deletion Polish**: The native workspace sidebar now asks for an inline confirmation before deleting a workspace, keeps the row in a pending state while the daemon unregisters it, surfaces command-send failures in the sidebar, and automatically selects another workspace after the selected one is deleted.

---

## [2026-04-28]

### Added
- **Native Canvas UI Test Automation Sidecar**: The native GPUI canvas app (`attn-spike5`) now exposes a TCP automation sidecar matching the Tauri app's bridge format, so external test scripts can drive both apps with the same client. Actions cover liveness (`ping`), full state inspection (`get_state`), session enumeration (`list_sessions`), window geometry (`get_window_geometry`), workspace selection (`select_workspace`), panel manipulation (`move_panel`), PTY input/inspection (`send_pty_input`, `read_pane_text`), and a structured event tap (`tail_events`) for cursor-based polling of in-process events when behavior needs verification beyond what get_state can show. The sidecar writes a discovery manifest at `~/Library/Application Support/com.attn.native[.<profile>]/debug/ui-automation.json` mirroring the Tauri layout but namespaced per profile. A `make scenario-native-canvas` target runs an end-to-end harness scenario that connects to the live binary and exercises the bridge.
- **Client Capability Handshake**: New `client_hello` daemon command lets clients identify themselves and advertise capabilities at connection time. The native canvas app sends `shell_as_session` (treats shell agents as first-class workspace sessions); the Tauri app sends an empty capability set and continues to filter shell-as-session panels out of its sidebar. Lets the daemon serve different behaviors per client without making one client's mental model leak into the other. Protocol version bumped 56 → 57, which forces the standard daemon/app version-mismatch reconnect on next install.

### Changed
- **UI Automation Gating Is Now Runtime, Not Build-Time**: Both the Tauri app and the new native sidecar decide whether to run the automation bridge at startup based on `ATTN_AUTOMATION` (explicit `1`/`0`) and `ATTN_PROFILE` (defaults on for `dev`, off for prod). Previously the Tauri side was gated by `ATTN_UI_AUTOMATION` / `VITE_UI_AUTOMATION` baked in at compile time, which meant every `make install` shipped a build with the bridge always-on. The `make build-app-ui-automation` target is gone; both `make install` and `make dev` now build the same binary and the runtime decides. **Breaking**: anyone relying on automation against a prod source install must now launch with `ATTN_AUTOMATION=1` to enable it. The bridge token has also moved from a predictable pid+nanos string to 32 OS-random bytes hex-encoded.

### Fixed
- **Automation Server Now Echoes Wire ID On Malformed Requests**: When a request fails JSON deserialization the server now best-effort extracts the raw `id` field (string, number, or bool) and echoes it back on the error response. Previously a malformed request was answered with a synthetic `ui-automation-{counter}` id that no client could correlate, so a multiplexing client looking up its own id would never match the response and the request would hang silently until timeout.

---

## [2026-04-26]

### Added
- **Daemon Workspace Entity (Native Canvas-UI Plumbing)**: The daemon now tracks a top-level `Workspace` concept distinct from sessions — a directory + multiple agents + panels that the upcoming native canvas UI groups together. Two new WebSocket commands (`register_workspace`, `unregister_workspace`) and three new events (`workspace_registered`, `workspace_unregistered`, `workspace_state_changed`) cover the lifecycle. Each workspace carries a rolled-up status computed from its member sessions (priority: working > waiting_input > pending_approval > idle > launching), recomputed and broadcast whenever any owned session's state changes. Sessions gain an optional `workspace_id` field, populated from the `workspace_id` you can now pass on `spawn_session`, and `initial_state` includes the current `workspaces` array. Workspaces and their session associations are durable: a new `workspaces` SQLite table plus a `workspace_id` column on `sessions` survive daemon restart, and the in-memory registry is rebuilt from disk on every start. Closing a workspace (via `unregister_workspace`) cascade-closes its sessions with a graceful SIGTERM, the same path the unix-socket `unregister` command uses. Registering a workspace upserts its directory into recent locations alongside CLI-spawned session directories. The Tauri app ignores all of this (the new events fall through its event switch as no-ops); only the protocol version moves from 55 to 56, which forces the standard daemon/app version-mismatch reconnect when you next install.

---

## [2026-04-25]

### Added
- **Per-Endpoint Profile For Remote Daemons**: Remote endpoints now carry a profile (the same knob as local `ATTN_PROFILE`), so a dev-profile attn can drive a dev-profile remote daemon side-by-side with prod. Set per endpoint in Settings (defaults to the calling daemon's own profile); threads through binary install path (`~/.local/bin/attn-<profile>`), data dir (`~/.attn-<profile>/`), socket, log, and WebSocket port on the remote. Existing endpoints stay on the default profile and behave exactly as before.

---

## [2026-04-23]

### Added
- **Side-by-Side Dev Install For Safe Attn-On-Attn Testing**: You can now run a development copy of attn alongside your live install without either stepping on the other. `make dev` builds and installs a sibling `~/Applications/attn-dev.app` with its own bundle identifier (`com.attn.manager.dev`), data directory (`~/.attn-dev/`), socket, log, and WebSocket port (`29849`). The dev app runs its own daemon, which never touches the prod daemon's state. The prod `make install` / `make install-daemon` targets refuse at parse time if `ATTN_PROFILE` is set in your shell, so you can't accidentally reinstall the live app while iterating on dev. For CLI work, `eval "$(attn profile-env dev)"` scopes every subsequent `attn` command to the dev daemon (`attn profile-env --fish dev | source` for fish); `attn profile-env --unset` reverts. The underlying knob is `ATTN_PROFILE=<name>`, which derives all paths and ports per profile; the default profile keeps today's behavior exactly. Dial failures now tell you which profile and socket they tried, and point at the other profile's daemon if it happens to be running.

---

## [2026-04-22]

### Changed
- **Internal Rename To Free The "Workspace" Name For A New Concept**: The daemon's split-pane-layout concept is now called "session layout" everywhere. The Go package moved from `internal/workspace` to `internal/sessionlayout`, the `WorkspaceSnapshot` type became `SessionLayout`, and the daemon↔client protocol renamed all `workspace_*` commands and events to `session_layout_*` (e.g. `workspace_split_pane` → `session_layout_split_pane`, `workspace_snapshot` → `session_layout`). Protocol version bumped from 53 to 54 so a stale daemon or client fails the version check instead of silently drifting. No user-visible behavior changes — this frees "workspace" for the upcoming top-level container that groups multiple sessions together.

### Fixed
- **Closing A Session Restores The Previous Selection**: Closing the active session used to leave the UI with nothing selected because the daemon sync cleared `activeSessionId` as soon as the session disappeared and the local removal path fell back to an arbitrary first-in-list. The store now tracks recently-active session IDs as an MRU history; when the active one goes away (either via explicit close or a daemon-driven removal such as a remote session dropping), the UI re-selects the most recent still-existing entry. Ghost IDs are pruned on every removal and filtered again when choosing a fallback, so sessions that were closed without ever being focused can't resurrect themselves.

---

## [2026-04-21]

### Fixed
- **Window Resize Scenario No Longer Depends On AppleScript Seeing The Tauri Window**: `scenario-tr401-local-window-resize`'s `normalize_window_bounds` step relied on AppleScript `System Events` for both reading and setting the window's position and size, which is unreliable for Tauri/wry windows — `count of windows of targetProcess` can return 0 even with a visible window, especially when attn was launched with `open -g` (background). The get path already had a UI Automation bridge (`get_window_bounds`), but its Rust shortcut returned a shape (`{x, y, width, height}` in physical pixels) the harness didn't understand (it expected `{logicalBounds: {...}}`), so every call silently fell through to the AppleScript fallback. The set path had no UI Automation option at all. Align the Rust `get_window_bounds` shape with the JS bridge, add a matching `set_window_bounds` that drives Tauri's window API directly, and let the harness try UI Automation before reaching for AppleScript.
- **Terminal Ready Gate No Longer Gives Up Silently When Layout Isn't Settled**: A freshly-split pane's `ResizeObserver` fires one RAF to measure the terminal and call `onReady`. If the container isn't positioned yet, `getScaledDimensions` returns null; if the renderer hasn't measured cells yet, the result has zero cols/rows. Both cases previously dropped out of the callback without scheduling another attempt, and no later ResizeObserver entry was guaranteed to re-run the check — the pane stuck at `runtimeAttached: false` and downstream scenario gates (`waitForPaneAttached`) timed out with no surviving clue. The gate now retries the RAF for up to ~1 s with a 50 ms backoff on null/zero dims, logs the bail branch (container disconnect vs null vs zero) on disk, and gives up loudly after the ceiling. Same symptom was intermittently hitting tr204 and deterministically hitting tr401 after the AppleScript fallback was removed.

- **Terminal Goes Blank After Closing A Split In A Relaunched Remote Session**: The websocket subscriber id was derived from `<client_ptr>:<sessionID>`, which stays stable when the same client reattaches to the same session during remount/relaunch. The PTY session's subscriber map is keyed by that id, so a second attach silently overwrote the first subscriber's callback in place; then when the first stream closed it emitted a `Detach` RPC that removed the subscriber id — now pointing at the *new* stream — leaving the session with no one to forward output to. Claude's post-SIGWINCH redraw bytes continued to be generated but had no subscriber, so the pane kept showing the stale narrow frame from before the close. Each attach now gets a monotonically unique subscriber id, so a dying stream's detach removes only its own subscription. Verified with the tr205-claude scenario (previously 0/2 passes, now 3/3) and a dedicated byte-level PTY probe that confirmed claude does emit full redraws on every resize.

### Changed
- **`scenario-tr201-local-relaunch-existing-split` Waits For Post-Split Reflow Before Baseline Capture**: After `split_pane`, the terminal keeps the pre-split wide buffer until the agent (claude) responds to SIGWINCH with a fresh narrow redraw. Sampling the main pane's visible content during that window captured the stale wide frame as the baseline, then after relaunch the restored pane showed the correct narrow frame. Baseline capture now waits for `visibleContent.summary.maxLineLength <= visibleContent.cols` before recording the baseline, eliminating the race.

---

## [2026-04-20]

### Changed
- **Harness Typing Is Focus-Agnostic**: `typeTextViaInput` no longer short-circuits when the target pane's input surface is not active, and no longer changes focus just to dispatch text. Pre-typing `waitForPaneInputFocus` waits that were only there to satisfy the old focus guard were removed from tr201, tr204, tr301 setup, tr401, and tr502. The two calls that actually assert focus as product behavior stay: tr301's "utility regains focus after session switch" and tr303's "click_pane focuses main."
- **Harness Restores The Caller's Frontmost App On Exit**: `UiAutomationClient` captures the caller's frontmost bundle at `launchApp()` time and re-activates it when `quitApp()` returns. Scenarios still run attn in the foreground because `open -g` puts the Tauri WKWebView into `NSWindowOcclusionState.occluded`, where rAF and ResizeObserver throttle and freshly-split panes stall at `runtimeAttached: false`. A small visible-but-not-key "corner panel" variant was prototyped (`#parkWindowAsPanel` in `uiAutomationClient.mjs`) but 3/3 tr204 runs under parking timed out on `waitForPaneAttached` vs 2/3 under floor on the same day, so we didn't ship it. The `#parkWindowAsPanel` helper is retained unused for follow-up experiments (e.g. always-on-top panel via a Tauri-side window config). With the restore in place, the visible effect of the current ship: attn comes forward when the scenario starts, runs, then the caller's original app (Slack, Ghostty, iTerm, etc.) automatically comes back when the scenario quits attn.

### Fixed
- **Harness No Longer Writes To Unattached Panes**: `scenario-tr401-local-window-resize` and `scenario-tr204-local-relaunch-formatting` now wait for `runtimeAttached=true` before writing into a freshly split pane. Previously, the focus gate could return while the pane was still finishing `attach_session`, leaving output only in worker scrollback. A companion `runtimeAttached` field is exposed through `get_pane_state` for scenarios that assert on it directly.

---

## [2026-04-19]

### Changed
- **Pane Paint-Coverage Assertions Are Focus-Free**: Harness scenarios (tr401, tr402, tr205, tr502) no longer screencap the attn window to assert post-close/post-resize paint coverage. Coverage is now computed from the terminal buffer through `analyzePaneTextCoverage`. The pixel path required attn frontmost because WKWebView serves a stale backing store while occluded; the text path works regardless of compositor state.
- **Real-App Harness Preserves Focus**: The `pnpm --dir app run real-app:smoke` flow now drives the packaged app entirely through the in-webview automation bridge — splitting, focusing, and typing into panes no longer synthesize `CGEvent` keystrokes or call `NSRunningApplication.activate(...)`. The packaged app is also launched with `open -g` (background) so it never steals frontmost on boot. Contributors can keep using another app while the harness runs.
- **`repro-older-pane-writability` Runs Focus-Free**: The older-pane repro is now bridge-only: splits, focus moves, and typed input all route through the automation bridge while still checking input ownership.
- **`scenario-tr502-remote-relaunch-splits` Typing Is Focus-Free**: The three remote-shell typing phases now go through `type_pane_via_ui` instead of `CGEvent` keystrokes, dropping three activations per run. The scenario still activates attn briefly on launch (the remote harness needs env-var delivery via spawn); the per-assertion activation is gone as of the text-coverage change above.
- **Spawn-With-Env Launch Bounces Focus Back To The Caller**: When a real-app scenario launches the packaged app via spawn (currently tr502, because LaunchServices and `open -g` don't propagate env vars into Tauri's window-creation path), the harness now records the caller's frontmost bundle before spawning, waits for attn's main window to appear via `CGWindowListCopyWindowInfo` (an AppleScript `count of windows` gate is unreliable for Tauri/wry — it returns 0 even with a visible window), then reactivates the caller. Attn is frontmost for roughly 300 ms per launch instead of the whole scenario.

### Added
- **`real-app:focus-probe` Scenario**: A synthetic scenario that activates Terminal.app as a witness, then exercises a split via both the legacy CGEvent path and the bridge-only path, recording `NSWorkspace.frontmostApplication` before and after each. It fails fast if the bridge path steals focus, and emits a `focus-probe.json` artifact for regression tracking.
- **AX-Based Input Driver Subcommands**: `InputDriver.swift` gained `activate_background`, `menu --path "File>New Session"`, and `frontmost` subcommands. The menu walker uses `AXUIElementPerformAction(kAXPressAction)` against native AppKit menus so window-chrome actions no longer require the app to be frontmost.

### Removed
- **`capture_window_screenshot` Automation Action**: The Tauri-side action (and its underlying `focus_main_window` helper) is gone. It called `window.set_focus()` + `screencapture -R` to feed harness pixel-coverage analysis; that pipeline has been replaced by the in-process text-coverage assertion described above. Diagnostic scripts that still want a PNG of the attn window continue to call `captureFrontWindowScreenshot` from `nativeWindowCapture.mjs`, which resolves bounds without activating the app. The webview-internal `capture_screenshot` action (used elsewhere for DOM-level snapshots) is unchanged.

---

## [2026-04-18]

### Added
- **OSC 52 Clipboard Forwarding**: When a remote program (Claude Code, vim, tmux, etc.) asks the terminal to copy text via the OSC 52 escape sequence, attn now writes that text to your Mac clipboard. This works over SSH to a Linux host without xclip or an X server — the copy happens in the Mac-side terminal emulator, not on the remote. Read requests (`OSC 52 ; c ; ?`) are refused to avoid leaking your clipboard to whatever is running on the remote.

### Changed
- **Selecting Text While An Agent Is Running**: Agents that enable terminal mouse tracking (notably Claude Code) forward click-drag to the agent instead of creating a selection, so attn's copy-on-select never fires. Hold **Option** while dragging to force a native selection — the same convention iTerm2, Terminal.app, and kitty use. This is now documented in the README.

### Fixed
- **Terminal Link Clicks**: Cmd/Ctrl-clicking a URL in the terminal opens it once, whether the TUI renders the URL as an OSC 8 hyperlink or as plain text. Fixes a regression where cmd-click stopped opening plain-text URLs, and where URLs that matched both renderings could open twice.
- **Diff Panel Font Scaling**: Cmd+=/Cmd+- now resizes the diff panel's file list and editor regardless of which pane is focused. The panel previously kept its own local font size that only updated when the panel itself had focus, and the file list ignored the global UI scale entirely.
- **Diff Panel `]` Advances Consistently**: Pressing `]` in the diff panel now marks the current file viewed and advances to the next file that still needs review. Previously `]` always searched from the top of the list, so once it landed on the first unreviewed file repeated presses were no-ops until `j`/`k` moved the selection elsewhere.
- **Diff Panel Keyboard Shortcuts On Open**: Opening the diff panel now moves focus into the panel so `j`/`k`, `]`, `e`, and friends work immediately. Previously the terminal kept focus and its hidden textarea swallowed the first keystrokes.
- **ChangesPanel → Diff Panel Clicks Always Apply**: Clicking a file in the ChangesPanel while the diff panel is already open now switches the diff view to that file (and re-clicking the same file after in-panel `j`/`k` navigation jumps back to it). Previously the panel only honored the first click on open.
- **Diff Panel `e` Toggles Hunks/Full**: `e` now flips between the Hunks and Full views that the UI actually supports. The previous handler tried to progressively widen context with `+10` per press, but the editor hardcoded three lines of context, so presses after the first did nothing visible and the "Hunks" button silently lost its highlight.
- **New Untracked Folders Show Individual Files**: When a branch adds a brand-new directory full of new files, the diff panel now lists each file instead of collapsing the whole folder into a single unusable entry. The branch-diff query was using `git status --porcelain` with its default `--untracked-files=normal`, which reports new directories as one `?? dir/` line.

## [2026-04-17]

### Fixed
- **Remote Endpoint Zombie Leak**: Failed WebSocket dials to remote endpoints over SSH no longer leave `<defunct>` `ssh` children behind. On macOS a slow or flapping remote could accumulate thousands of zombies over a day and exhaust `kern.maxprocperuid`, producing `fork: Resource temporarily unavailable` across the whole user session.

## [2026-04-16]

### Added
- **Send To Claude From Diff Panel**: Unresolved review comments can again be sent to the active agent session from the diff panel — individually or grouped as "Send unresolved (N)". The panel closes on send so the terminal is visible.
- **Multi-Line Comment Ranges**: Selecting multiple lines and adding a comment now preserves the full range and includes it in send-to-Claude references (e.g. `L5-L10`).
- **Dashboard Pane Debug Toggle**: A toggle in the Dashboard footer enables pane runtime debug logging for diagnosing terminal focus and render issues.

### Fixed
- **Comment Form Focus Theft**: Typing in a diff-panel comment or search form no longer loses focus as the terminal emits output in the background. Overlapping focus-retry chains and an unstable workspace binder were letting terminal focus preempt active form input.
- **Ghost Click Targets In Closed Dock Panels**: Closed side panels no longer intercept clicks on the diff editor. Descendants with `pointer-events: auto` could override the panel's `pointer-events: none`; closed panels are now fully `inert`.
- **Duplicate Terminal Link Opens**: Cmd-clicking a link in the terminal no longer opens the URL twice. The inline link handlers were redundant with the Tauri opener plugin.
- **Orphan Comment Cross-Branch Cleanup**: Switching branches while the diff panel was open could misclassify valid comments on the new branch as orphaned and auto-delete them. Cached diff data is now cleared on branch change so cleanup waits for fresh data before running.

### Removed
- **Won't Fix**: The "won't fix" review-comment state has been removed end to end — UI, protocol, daemon handlers, and store fields. Migration 33 drops the related columns. Comments are now strictly resolved or unresolved.

## [2026-04-14]

### Fixed
- **Mute Remote Sessions**: Muting a session on a remote endpoint now works correctly. The mute command was not being forwarded to the remote daemon, causing it to silently no-op.
- **Sync Button Version Re-Prompt**: After successfully bootstrapping a remote endpoint, the home screen no longer re-shows the version-mismatch banner on the next connection attempt.
- **Inline Comment Form Stability**: Pasting into a comment textarea now works correctly (keystrokes were being intercepted by the editor). Opening a comment on one file, switching to another file, and switching back now restores the open form and any typed draft. Pressing Escape to dismiss a form now clears the draft so stale text cannot be submitted later.

## [2026-04-13]

### Added
- **Muted Sessions**: Sessions can now be muted to park them out of active attention surfaces without closing them. A 🔕 button appears on session rows in the sidebar on hover; muted sessions move to a collapsed "Muted Sessions" section at the sidebar bottom. The dashboard shows a "Muted Sessions (N)" summary group that navigates to the sessions view and expands the muted section on click. Unmuting restores the session to the normal list in its current state. Muted state persists across restarts.

## [2026-04-12]

### Fixed
- **Remote Endpoint Sync Detection**: When connecting to a remote daemon built by a different machine, the home screen now shows a warning banner with a Sync button instead of silently connecting. Clicking Sync reinstalls the remote binary from your local build and restarts the daemon. The endpoint is shown as unavailable (greyed out in the location picker) until synced.
- **Remote Endpoint Bootstrap Loop**: Reconnecting to a remote endpoint after a clean disconnect no longer re-bootstraps the daemon binary. Bootstrap now runs only on the first connection attempt per loop lifetime, or when the daemon is actually unreachable — eliminating the ping-pong between two machines sharing the same remote daemon.
- **Protocol Version Mismatch Banner**: Connecting to a remote daemon running a different protocol version surfaces the same Sync banner instead of auto-reinstalling. A "version ahead" warning is shown when the remote is newer than the local client.

## [2026-04-12]

### Added
- **Native UI Spike 4 — Terminal Panels on Canvas**: New `attn-spike4` binary merges the terminal surface (spike 2) with the infinite canvas (spike 3). Up to three live agent terminals attach to daemon sessions and appear as draggable, resizable panels on the canvas. Click a terminal body to focus it for keyboard input; drag its title bar to move it; drag corner handles to resize it and reflow the PTY. Zoom changes update visible cell counts automatically. A blue border highlights the focused panel.
- **Native UI Spike 3 — Infinite Canvas**: New `attn-canvas` binary proves the GPUI-based canvas interaction model. Pan by dragging empty space, zoom toward cursor with Cmd+scroll or regular scroll, drag panels by their title bars, and resize panels by dragging their corner handles. Eight dummy panels are laid out at fixed world positions across an infinite dot-grid canvas. Viewport culling skips off-screen panels every frame.

### Fixed
- **Location Picker Viewport Shift**: Closing the location picker no longer shifts the entire viewport left. WebKit's `scrollIntoView` was walking past the fixed overlay and scrolling the app shell; `overflow: clip` on `.app` prevents this.

## [2026-04-11]

### Changed
- **App-Owned Daemon Startup**: Desktop app startup now routes through a bundled-binary `attn daemon ensure` flow so the app asks its own runtime to reconcile, replace, and health-check the local daemon before connecting instead of treating any live socket as good enough.
- **Source Dev Install Flow**: `make install` now updates the installed app's bundled `attn` sidecar and runs `daemon ensure`, while `make install-all` becomes a deprecated shim to the simpler default source install path.
- **Install Surface Simplification**: Remove the CLI-only Homebrew formula from the supported install and release surface, update cask/docs accordingly, and stop steering app users toward a standalone `attn` install as part of normal setup or upgrades.
- **New Session Location Picker**: The location picker now keeps the typed path and highlighted result separate, so arrow keys and clicks move a transient highlight without rewriting the query, hover stays passive throughout the flow, dialog shortcuts are owned by the picker instead of a global key trap, and `Tab` completion stays an explicit accept action instead of silently becoming the path that launches.
- **Repo And Worktree Chooser**: The repo chooser now opens only for actual repo or worktree roots, preselects the exact worktree path you typed even when Git reports canonicalized filesystem paths, keeps remove/create flows on physical destinations, and focuses on openable destinations plus worktree actions instead of mixing in branch rows.
- **YOLO Target Toggle UI**: The repo chooser no longer shows a separate launch-mode row or `⌥Y` affordance; YOLO is once again exposed only by selecting the same target again, with that behavior explained in the picker copy.

### Fixed
- **Packaged-App Daemon Upgrade Reconciliation**: App startup now verifies that the live local daemon matches the daemon binary the current install would launch, so Homebrew and packaged-app upgrades replace stale daemons from older install paths instead of silently reusing them until session startup fails.
- **macOS Worker Binary Fallback**: Worker-side PTY recovery now checks both `~/Applications/attn.app` and `/Applications/attn.app`, so packaged installs can recover the bundled `attn` binary even when Homebrew placed the app in the system Applications folder.
- **Location Picker Path And Chooser Stability**: Submitting `/` now inspects the filesystem root instead of collapsing to the current directory, and stale inspect or repo-info responses no longer reopen old chooser state after you change targets, go back, or close and reopen the picker.

## [2026-04-10]

### Added
- **Packaged-App Terminal Validation**: Added a serial packaged-app regression matrix plus relaunch, resize, focus, redraw, and remote cleanup scenarios, along with deterministic replay fixtures and richer visible-content and native-render diagnostics for validating real terminal behavior instead of relying on screenshots or full-buffer text alone.

### Changed
- **Terminal Runtime And Harness Discipline**: Reorganized PTY attach, replay, geometry, and pane lifecycle handling into clearer frontend runtime helpers, and tightened packaged-app preflight, build fingerprint checks, scenario locking, and remote isolation so the app and harness consistently exercise the intended binaries and session state.

### Fixed
- **Split, Relaunch, And Replay Stability**: Improved split-close recovery, focus handoff, relaunch restore behavior, Codex header preservation, same-direction split sizing, hidden-session geometry handoff, remote split readiness, and worker cleanup so terminals keep the right content, width, and responsiveness across close, remount, resize, and app-reopen paths.

### Removed
- **Temporary Relaunch Fuzz Canary**: Removed the packaged-app `TR-206` relaunch fuzz scenario after replacing it with more deterministic replay-level coverage.

## [2026-04-07]

### Fixed
- **Codex Idle Classification On Remote Daemons**: Stop-time Codex classification now runs from the session repository directory instead of the daemon's ambient working directory, so remote Codex sessions no longer fall back to `unknown` just because the classifier subprocess hit the CLI trust check.
- **Remote Split Freeze On Codex Sessions**: WebSocket attach replay now drops redundant full scrollback when a fresh screen snapshot is available, so opening a split on a remote Codex session no longer has to push multi-megabyte replay payloads through the UI just to redraw the current screen.
- **Remote Split Shell Reattach Routing**: Split-pane utility runtimes now inherit their parent session's endpoint and are treated as daemon-known PTYs, so reopening or remounting a remote split attaches to the existing remote shell before falling back to respawn instead of hanging on a misrouted local `spawn_session`.
- **App Launch Terminal Replay Weight**: WebSocket attaches now derive a visible-frame snapshot from buffered PTY output when no live snapshot exists, so reopening the app no longer has to replay multi-megabyte hidden-session scrollback just to restore the current screen.

### Added
- **Endpoint Re-bootstrap Action**: Remote endpoint cards in Settings now include a `Re-bootstrap` action that disables and re-enables the endpoint in one click, making it easier to force the local daemon to re-push and reconnect a remote daemon after local installs.

### Changed
- **`Cmd+W` Close Semantics**: `Cmd+W` now stays inside the app and closes the active utility pane when one is selected, otherwise closes the active session, so it no longer falls through to closing the whole app window just because focus is outside a split terminal.
- **Split Session Close Confirmation**: Closing a session that still has split terminals open now asks for confirmation before tearing down the whole session, with `Enter`, `Space`, or `Y` confirming and `N` or `Esc` canceling.
- **PR Review Provider**: Replace the patched Hodor GitHub workflow with `victorarias/shitty-reviewing-agent`, running on OpenRouter with `minimax/minimax-m2.7` and the `OPEN_ROUTER_API_KEY` secret. Removes the `.github/hodor` patch and `.hodor` skill directory along with it.

---

## [2026-04-06]

### Changed
- **Embedded Phone Terminal**: Rebuild the daemon-served mobile web client around `ghostty-web` with a dedicated session list, a terminal-first phone layout, embedded build metadata, and the existing PTY websocket protocol.

### Fixed
- **Embedded Phone Terminal Stability**: Real-phone scrolling, typing, quick actions, keyboard open/close, and keyboard-dismiss behavior now work without depending on attach replay hacks, including a dedicated `Ctrl+C` shortcut and no-store asset serving.
- **Embedded Phone Terminal Layout**: The web terminal now commits the visual viewport width as well as height, and exposes `A-` / `A+` controls in the top bar through a settled resize transaction so narrow phone viewports fit on-screen and text size can be tuned live without destabilizing the initial attach geometry.
- **Embedded Phone Terminal Touch Scroll**: Touch drags now distinguish real scrollback, alternate-screen mouse tracking, and alternate-scroll mode instead of always faking `Up` / `Down`, so supported apps can still scroll while prompt-driven sessions stop accidentally walking history.
- **Embedded Phone Terminal Diagnostics**: Add daemon-backed viewport instrumentation plus PTY rendering guidance so focus and viewport bugs can be diagnosed from real-device traces instead of browser emulation alone.
- **Build Metadata Injection**: Share version and build-time metadata across `attn --version`, daemon health output, source/bootstrap builds, Homebrew packaging, and build/install flows so it is easier to identify the running daemon build and `install-all` leaves the newest daemon running.
- **Pane Runtime Binder Ordering**: Preserve early split-pane terminal input during initial mount and keep pane drain sequencing tied to render flush callbacks so shell startup probes and terminal automation no longer race the pane lifecycle.

## [2026-04-04]

### Added
- **Launch YOLO Preference**: The new-session location picker and repo/worktree picker now expose a keyboard-friendly `YOLO` toggle that launches sessions with each agent's approval-bypass equivalent, and the chosen value is remembered per target daemon so local and remote hosts keep independent defaults.

### Changed
- **Release Signing & Notarization**: The GitHub macOS release workflow now imports a `Developer ID Application` certificate from GitHub Actions secrets, signs release builds with the real Apple identity, notarizes both the packaged app and the rebuilt DMG, and staples the notarization tickets before publishing the Homebrew cask artifacts.
- **Tailscale Web Access**: The mobile web client now uses the machine&apos;s existing Tailscale device via `tailscale serve` instead of registering a second embedded tailnet node, and Settings now report the host device URL/login state rather than a separate attn hostname.
- **Remote Endpoint Web Access**: Connected remote daemons now surface their own Tailscale Serve status, URL, DNS name, and errors in endpoint capabilities, and the Settings modal can toggle each remote host&apos;s `tailscale_enabled` state through the remote daemon instead of proxying web access through the local machine.

### Fixed
- **Remote Sidebar Session Actions**: Remote-host sessions now show the same hover-only reload and close buttons as local sessions in the left sidebar.
- **Hidden Session Terminal Repaint**: Switching back to a previously hidden session now forces a real size bounce when the measured cols/rows are unchanged, so main panes no longer stay rendered as a narrow stale column until a later resize.

## [2026-04-03]

### Added
- **Remote Daemon Hub**: Connect to remote machines over SSH, bootstrap and manage remote `attn` daemons, and surface remote sessions alongside local ones in the dashboard with endpoint badges. Remote sessions get full PTY interactivity, git status, diff/review panels, and review-loop support routed through the local hub.
- **Remote Session Creation**: The new-session picker can target connected remote endpoints, browse remote directories, show per-endpoint recents, and create remote worktrees — all through daemon websocket commands instead of local filesystem access.
- **Packaged Remote Smoke Coverage**: End-to-end packaged-app harness that bootstraps a real SSH endpoint, exercises remote session creation, diff/review panels, review-loop flows, and picker parity against `ai-sandbox`.
- **Terminal Copy-on-Select**: Selecting text in terminals copies it automatically with whitespace cleanup. `Cmd+Shift+C` copies as markdown, detecting colored text as inline code.
- **UI Perf Harness**: Packaged-app benchmark that samples CPU, RSS, and frontend terminal/diff/review perf at repeatable checkpoints, including PTY transport mode comparisons.

### Changed
- **PTY Output Backpressure**: Pace live terminal output with write completion and websocket acknowledgements so the daemon stops flooding terminals faster than they can render.
- **Linux Release Artifacts**: Tagged releases now ship standalone `attn-linux-amd64` and `attn-linux-arm64` daemon binaries, with a release-preflight workflow for branch-safe verification.
- **Compiled Versioning**: The daemon reports an explicit compiled version via `attn --version`, and the app preflights binary protocol compatibility before restarting a mismatched daemon.
- **Cross-Compile Path**: Use `zig cc` for macOS-to-Linux cgo builds with fingerprint-based dev caching, so remote-daemon iteration produces SQLite-capable Linux binaries without a Linux box.

### Fixed
- **Terminal Scroll & Cursor**: Fix viewport scroll jump during fast TUI output, ghost cursor reappearing after resize, and scroll pin not resetting on session respawn.
- **Remote Daemon Robustness**: Wider startup readiness windows for SSH-bootstrapped daemons and packaged-app cold boot, cgo-less in-memory fallback that actually retains state, correct `~` expansion on the remote host, and Linux PTY spawn no longer fails with EPERM.

### Removed
- **Terminal Coalescing Experiment**: Remove the frontend write-coalescing config and debug plumbing after it repeatedly caused rendering artifacts in both DOM and WebGL renderers.
- **Unused Monaco Dependencies**: Remove stale Monaco editor packages after the review UI fully moved to CodeMirror.

## [2026-03-16]

### Fixed
- **`attn` in PATH for cask-only installs**: Prepend the wrapper binary's directory to PATH when spawning agent sessions so Claude Code skills can find `attn` as a bare command even when installed only via the Homebrew cask.

## [2026-03-15]

### Removed
- **Ad-hoc code signing**: Remove `codesign -s -` from `make install` and always strip the bundled sidecar signature in app builds. Quarantine removal (`xattr -d`) is still applied.

## [2026-03-14]

### Changed
- **Pane Zoom Mode**: Add `Cmd+Shift+Z` as a transient workspace zoom that expands the active pane across nested splits without hiding the surrounding panes, allows you to arm zoom before a split exists, retargets automatically when you move focus to another pane, and lights up the sidebar shortcut hint while zoom is active.
- **PR Review Provider**: Switch the advisory Hodor GitHub workflow from Vertex Gemini to OpenRouter, now targeting `qwen/qwen3-coder-next` with the `open_router_api_key` secret.
- **Sidebar Dock Shortcut Hints**: Show the split-pane and pane-navigation shortcuts (`Cmd+D`, `Cmd+Shift+D`, `Cmd+Alt+Arrow`) in the left sidebar’s Dock footer so the new session workspace controls are visible where you browse sessions.
- **Hodor Review Runtime Budget**: Install `pnpm` and the app dependencies before Hodor runs, remove verbose logging, and lower review reasoning effort to medium so PR reviews spend fewer turns on missing-tooling dead ends.

### Fixed
- **Worker Binary Override Semantics**: Keep `ATTN_PTY_WORKER_BINARY` authoritative when explicitly configured, so a missing override now fails closed instead of silently spawning some other `attn` binary from fallback search paths.
- **Worker Binary Re-Resolution Safety**: Cache implicitly discovered worker binary paths behind a dedicated lock and keep the recovery path for daemon-owned installs covered by a unit test.
- **Claude Repaint After Closing Splits**: Closing the active split pane now re-fits the surviving session terminal after the workspace collapses, so the main Claude pane redraws immediately instead of staying visually stale until a window resize or focus-mode change.

## [2026-03-10]

### Changed
- **GitHub PR Review Automation**: Replaced the `victorarias/shitty-reviewing-agent` PR review workflow with Hodor on Vertex AI using `google-vertex/gemini-3-flash-preview`, while keeping the workflow advisory and fork-safe.

### Added
- **Hodor Review Guidance**: Added a repository-specific Hodor skill and maintainer docs for the PR review workflow, including the local patch required for Google/Vertex model parsing in upstream Hodor `v0.3.4`.
- **Real App Smoke Harness**: Add a packaged-macOS automation harness that launches `/Applications/attn.app`, creates a real session through the deep-link path, splits panes with `Cmd+D`, types into the utility shell, and verifies PTY scrollback through the production daemon websocket.
- **Older-Pane Writability Repro Harness**: Add a second packaged-app automation scenario that creates two split utility panes, refocuses the older pane with a real window click, and checks whether it still accepts shell input after the newer pane exists.
- **Dev-Only UI Automation Bridge**: Add a build-gated localhost automation bridge for the Tauri app so packaged-app tests can create sessions, split/focus panes, write to runtimes, and inspect workspace state without taking over the user’s keyboard and mouse.

### Changed
- **Bridge Repro Stability**: The packaged-app UI automation bridge now supports fresh app relaunches, server-side request logging, frontend responsiveness checks, pre-launch daemon cleanup of stale full-flow sessions, and diff-based shell-pane selection so the main-pane return repro fails much more consistently in the real bug region instead of drifting during bootstrap.

### Fixed
- **Main Pane Return After Split**: Returning from a split shell to the main Claude pane no longer forces a fresh PTY reattach on every remount, so typing in the main pane continues to render after the split instead of going visually dead until another reconnect.
- **Queued Pane Output on Remount**: Split panes now replay PTY data that arrived while their terminal view was temporarily unmounted, so output generated during layout switches or session hops is not silently dropped before the pane reattaches.
- **`Ctrl+W` Terminal Editing**: Terminal panes no longer treat `Ctrl+W` like the macOS close-panel shortcut, so shells and line editors can use it to delete the previous word as expected.

## [2026-03-09]

### Added
- **Persistent Split Workspaces**: Persist each session’s split-pane workspace in the daemon/store so nested layouts, active panes, pane titles, and shell-pane runtime mappings survive app relaunches and daemon recovery.

### Changed
- **Daemon-Owned Workspace Control Plane**: Move split-pane creation, close, focus, and rename authority into the daemon with dedicated workspace protocol messages and snapshot/update events, while the frontend now renders daemon snapshots instead of mutating the canonical split tree locally.
- **Attached Shell Runtime Recovery**: Reconcile recovered shell-pane PTY runtimes against persisted workspace metadata at startup, prune missing panes from saved layouts, and clean up orphaned shell runtimes that no longer belong to any workspace.
- **Spatial Pane Navigation**: `Cmd+Alt+Arrow` now moves focus by panel geometry instead of creation order, with `Up/Down` respecting stacked panes and `Left/Right` respecting side-by-side panes; when there is no pane in that direction, focus falls through to the previous or next session.
- **Unified Pane Runtime Binding**: Main session panes and split shell panes now share the same workspace-level runtime binding, so remount, restore, resize, and keyboard wiring follow one terminal lifecycle path instead of separate store and UI implementations.
- **Centralized PTY Event Routing**: The session workspace UI now routes PTY output through one app-level runtime registry instead of letting every mounted workspace subscribe to the PTY event bus independently, which makes pane/runtime delivery a single explicit ownership graph.
- **Explicit Workspace vs View-State Model**: Frontend sessions now store daemon-owned workspace topology separately from the daemon’s last-active-pane hint, while live pane selection stays client-local in `App`, which makes the UI ownership boundary clearer for future remote or multi-client work.
- **Dedicated Workspace View Controller**: The client-side pane-selection and topology-reconciliation logic now lives in a dedicated frontend hook instead of being embedded inline in `App`, which gives the workspace UI a cleaner controller boundary and direct unit coverage.
- **Dedicated Workspace Debug Harness**: The workspace-specific test helpers and pane debug globals now live in their own hook instead of inside `App`, which keeps the top-level app component focused on orchestration rather than dev-only terminal diagnostics.
- **Composed Workspace Controller**: The frontend workspace layer now exposes one composed controller hook for pane selection, workspace handle registration, PTY event routing, fit/text/size access, and debug wiring, so `App` consumes the workspace system instead of owning its internals.

### Fixed
- **Main Session Focus After Split Return**: Clicking back into the main Claude/Codex pane after working in a split now reclaims keyboard focus immediately, without needing a session refresh or waiting on the daemon workspace round-trip.
- **Workspace Quick-Find and Reload Pane Context**: Session-level quick find and reload sizing now read from the active workspace pane/runtime instead of a store-owned main-terminal ref, keeping those actions aligned with split-pane focus.
- **Source Install Daemon Startup Path**: `make install` and `make install-app` now point both the local CLI and the packaged app sidecar at a stable installed daemon binary instead of a transient Tauri release artifact path that could disappear after rebuilds and leave the daemon unable to start.

## [2026-03-08]

### Changed
- **Split Session Workspace**: Let attached session terminals open directly inside the main session area as split panes beside the primary session terminal, with `Cmd+D` and `Cmd+Shift+D` creating new vertical or horizontal splits in the active session.
- **Shortcut Remap for Split Workflow**: Move dashboard navigation to `Cmd+Option+D` and the diff dock to `Cmd+Shift+G` so the split-terminal shortcuts can own the `D` key family in session view.
- **Right Dock Default Layout**: Start the session view with the compact layout by leaving the diff dock closed until you explicitly open it with `Cmd+Shift+G`.
- **Review Loop Summary Space**: Let the latest-summary card in the review-loop sidebar grow substantially taller before it starts scrolling, so longer round summaries are easier to read in place.

### Fixed
- **`install-all` Daemon Startup Race**: Stop restarting the local `~/.local/bin/attn daemon` as part of `make install-all`, so opening the packaged app no longer races between a transient local daemon and the bundled app daemon during worker-backend startup.
- **App Bundle Install Corruption**: Stop replacing `/Applications/attn.app` with a plain `cp -r` while the packaged app may still be running; `install-app` now shuts down the existing app/daemon first and uses `ditto` so the bundled `attn` sidecar is preserved in the installed app.
- **Source Install Binary Stability**: Source-based installs now symlink both `~/.local/bin/attn` and the packaged app’s `Contents/MacOS/attn` sidecar to the stable Tauri release binary, avoiding the disappearing or invalid copied binaries seen in direct install locations on this machine.
- **Worker PTY Startup Probe Flakiness**: Give worker-sidecar startup more time during daemon boot and add clearer worker startup logs so slow post-install launches are less likely to fall back to embedded mode and mark live sessions only as recoverable.
- **Diff Detail Panel Exit Animation**: Keep dock panels in the right-dock stack through their close transition, so the detailed diff/review panel now slides out smoothly on `Cmd+Shift+E` and `Esc` instead of disappearing abruptly.

## [2026-03-07]

### Changed
- **Session Sidebar Action Strip**: Move review-loop access into a new icon-based sidebar header tool row alongside editor, diff-panel, and PR-drawer controls, and let the diff panel be shown or hidden from that strip.
- **Review Loop Session Overlay**: Remove the full-width review-loop bar above the active session and keep the review-loop drawer as an app-controlled overlay with its primary actions in the drawer header.
- **Shared Sliding Side Panels**: Refactor the review-loop drawer and PR attention drawer onto one shared side-panel shell so they both anchor to the right edge, animate with the same slide-in/slide-out behavior, and stack beside the diff panel instead of overlapping it.
- **Unified Session Right Dock**: Replace the old mix of fixed layout panels, one-off drawers, and separate review view with a single dock-managed panel system for diff, review loop, PR attention, and the in-app review/editor panel.
- **Diff Detail Cleanup**: Rename the old review-oriented diff panel to a diff-detail surface, remove the legacy in-panel AI review workflow, and keep the main review loop as the only review automation path in the app UI.
- **Live Review Loop Detail Updates**: The review-loop panel now widens further, renders the latest summary as markdown, auto-opens the log while running, and updates the visible log and touched-file list incrementally during a live iteration instead of only after completion.

## [2026-03-06]

### Added
- **SDK Review Loop Data Model**: Add dedicated review-loop run, iteration, and interaction types plus SQLite tables so the SDK-based loop can persist append-only history without reusing the old session-scoped PTY loop table.
- **SDK Review Loop Execution Path**: Add daemon-side SDK review-loop orchestration with autonomous iteration, structured outcomes, `awaiting_user` pauses, and same-loop answer/resume handling.
- **Review Loop Handoff CLI Path**: Add `attn review-loop answer` plus `--handoff-file` and `ATTN_SESSION_ID` inference support for `attn review-loop start`, so the main agent can trigger loops without the old `advance` callback model.
- **Deterministic Review Loop Harness**: Add a scripted daemon-level review-loop harness with timeline capture so SDK loop scenarios can be exercised without real Claude or PTY automation.

### Changed
- **Review Loop Persistence Foundation**: Add store APIs and tests for run-oriented review-loop records, active-run lookup by source session, and same-loop question/answer interaction history to support the SDK pivot.
- **Review Loop App Contract**: Replace the PTY-era review-loop UI/socket status flow with run-oriented `running`, `awaiting_user`, `stopped`, `completed`, and `error` states, and add an in-app answer flow for blocked loops.
- **Claude attn Skill**: Update the installed Claude skill to use review-loop start and answer commands instead of the removed PTY-era `advance` instruction.

## [2026-03-05]

### Added
- **Session Review Loop**: Add daemon/store/CLI support for session-level review loops, including persisted loop state, iteration limits, explicit `attn review-loop advance` handoff, and best-effort stop via PTY `ESC`.
- **Session Review Loop Controls**: Add active-session UI for starting, stopping, inspecting, and editing review-loop iteration limits without using `ReviewPanel`.
- **Saved Review Loop Prompts**: Add prompt preset persistence in settings so custom review-loop prompts can be saved and reused from the active-session loop UI.
- **Review Loop Session Indicators**: Add loop-status badges in the session sidebar and dashboard so active/completed/stopped loops are visible without selecting the session.
- **Review Loop Planning Docs**: Add an implementation plan in `docs/plans/2026-03-05-review-loop.md` and track the work in `TASKS.md`.

### Changed
- **Protocol Update**: Extend the protocol and generated types for review-loop commands, loop update/result events, PTY input source tagging, and persisted loop state, and bump protocol version to `34`.
- **Manual User Takeover Handling**: Manual user prompt submission now stops active review loops instead of letting automation schedule another pass behind the user's back.

## [2026-02-26]

### Added
- **Agent Transcript Watcher Behavior Interface**: Add `TranscriptWatcherBehaviorProvider` in the agent driver layer so each agent can define its own transcript lifecycle parsing, activity policy, dedupe behavior, and classification guard logic.
- **Agent Daemon Policy Interfaces**: Add driver-level policy hooks for startup recovery behavior, PTY state filtering, resume-ID lifecycle, transcript classification extraction, and executable-aware classifier dispatch.

### Changed
- **Watcher Loop Separation**: Daemon transcript watcher now runs a generic loop and delegates all agent-specific decisions to driver-provided watcher behaviors, removing hardcoded Claude/Codex/Copilot branches from daemon watcher code.
- **Built-in Agent Watcher Policies**: Move Claude hook-freshness classification guard, Codex lifecycle/working heuristics, and Copilot pending-approval turn policy into `internal/agent` behavior implementations.
- **Daemon Agent Branch Removal**: Move remaining daemon agent conditionals (recoverability, PTY-state acceptance, stop-hook resume extraction, and stop-time transcript/classifier strategy) behind agent policies and helpers so daemon logic remains agent-agnostic.

## [2026-02-24]

### Fixed
- **False Idle Classification During Claude Tool Execution**: Claude sessions running long tools (e.g., nolo production queries) were falsely classified as idle because the PTY working detector only recognized 4 specific glyphs. Expanded to the full Dingbats decorative star/asterisk range (U+2722–U+274B).
- **Transcript Watcher Guard for Active Claude Sessions**: The transcript watcher no longer triggers classification when hooks confirm a Claude session is actively working or pending approval, preventing the classifier from overriding authoritative hook state during tool execution.
- **Timestamp Precision Races**: State timestamps now use RFC3339Nano (nanosecond precision) instead of RFC3339, preventing same-second races where stale classifier results could overwrite fresher hook-driven state updates.

## [2026-02-22]

### Added
- **Agent Driver Abstraction**: Add a new `internal/agent` driver layer (registry + per-agent driver files) with opt-in capabilities for hooks, transcript discovery/watching, classifier, state detector, resume, and fork support.
- **Capability Env Overrides**: Add per-agent capability toggles via environment variables (for example `ATTN_AGENT_CLAUDE_TRANSCRIPT=0`) so features can be turned on/off without code changes.
- **Generic Launch Preparation Hook**: Add optional driver pre-launch setup (`LaunchPreparer`) so agent-specific prep (like Claude resume transcript copy) is encapsulated in the agent driver.
- **Generic Settings Writer**: Add `wrapper.WriteSettingsConfig()` for writing driver-provided settings/hook files (not Claude-specific anymore).
- **Minimal Pi Driver**: Add an initial `pi` driver with transcript/hook/classifier/state-detector capabilities disabled by default, so Pi can be integrated incrementally.
- **Dynamic Agent Settings Surface**: Settings now carry per-agent availability and executable keys for attn-owned drivers.
- **Copilot Resume Transcript Discovery API**: Add `transcript.FindCopilotTranscriptForResume()` to expose resume-ID transcript lookup as shared transcript package functionality.

### Changed
- **Protocol Update**: Expand protocol payloads for generic executable + `pi` compatibility fields, and align app/daemon handshake on protocol version `32`.
- **Unified In-App Agent Launcher**: Replace per-agent direct launch duplication in `cmd/attn/main.go` with a shared `runAgentDirectly()` path that uses driver capabilities.
- **Agent Selection UI is No Longer Hardcoded to 3 Agents**: New-session picker and settings modal now render agent choices dynamically from availability/settings keys rather than fixed Codex/Claude/Copilot button sets.
- **Dynamic Executable Wiring from UI to Spawn**: Frontend now sends agent-specific executable overrides through a generic spawn field, enabling non-hardcoded agents (including Pi) without bespoke frontend plumbing.
- **Transcript Watch Eligibility**: Daemon transcript watcher now checks driver capabilities instead of hard-coded agent-name allowlists.
- **Transcript Discovery + Bootstrap**: Transcript watcher now resolves transcript path and bootstrap tail size strictly through agent drivers.
- **Stop-Time Classification Gate**: When transcript capability is disabled for an agent, stop-time classification now skips transcript parsing and marks the session idle instead of forcing transcript-dependent logic.
- **PTY Spawn Executable Plumbing**: Add generic `Executable` plumbing through daemon -> PTY backend -> worker runtime so selected CLI paths are passed per agent, while keeping existing agent-specific executable fields for compatibility.
- **Agent Resolution for Spawn/Register**: Daemon now preserves/accepts registered agent-driver names instead of always coercing unknown values to built-in agents.
- **Crash-Recovery Session Handling**: After daemon restart recovery, stale sessions without a live PTY are now handled by agent capability: Claude sessions are marked recoverable and can be reopened, while non-recoverable sessions are automatically reaped.
- **New-Session Resume UI Simplification**: Remove the Location Picker resume toggle and shortcut so new sessions always start with a fresh attn-managed session ID; resume behavior remains dedicated to recoverable crash-restart flows.
- **Session Reload Control**: Sidebar session rows now show a small reload button on hover (stacked below close) to restart the underlying PTY for the same session ID.

### Fixed
- **Protocol Handshake Version Drift**: Frontend WebSocket protocol constant now matches daemon protocol `32`, preventing immediate disconnects after upgrading.
- **Classifier Capability Enforcement**: Stop-time classification now honors per-agent `classifier` capability toggles and skips LLM classification when disabled.
- **Dead Agent Driver Abstractions**: Remove unused transcript-handler and state-detector provider interfaces from the driver layer to reduce indirection and avoid stale integration paths.
- **Agent Isolation Cleanup**: Remove legacy transcript helper wrappers in `cmd/attn/main.go` and remove daemon-side hardcoded transcript discovery/bootstrap fallbacks so transcript behavior now comes from drivers.
- **Executable Override Injection**: PTY spawn now avoids forcing default `ATTN_*_EXECUTABLE` env vars, preserving login-shell/env-based executable selection unless an explicit override is set.
- **Todo Priority over Transcript Capability**: Stop-time state classification now evaluates pending todos before transcript-capability short-circuits, so unfinished todo lists still surface as `waiting_input`.
- **Location Picker Shortcuts**: Agent keyboard shortcuts now index only available agents.
- **Claude Session Reopen After Crash**: Opening a recoverable Claude session now re-spawns it with the same session ID, allowing Claude to resume conversation history instead of failing with a missing-PTY error.
- **Claude Recoverable Resume Path**: Recoverable Claude sessions now respawn with `--resume <session-id>` (instead of a plain same-ID spawn), matching the first-run/resume contract and reducing same-ID startup conflicts.
- **Resume-Picker Recovery ID Drift**: Hook events now sync Claude’s actual `session_id` back to the daemon (`set_session_resume_id`), persist it in session state, and reuse it during recoverable spawns so restart recovery resumes the real Claude conversation even when attn ID and Claude ID differ.
- **Claude Reopen Guardrail**: Reopening known Claude sessions now attempts resume recovery even when a stale `recoverable=false` flag slips through after daemon churn, and spawn-time ID mapping now still prefers stored `resume_session_id`.
- **Recoverable Flag Consistency**: Recoverable markers are now cleared once a live worker session is confirmed, preventing stale recovery badges.
- **Worker Probe Early-Exit Detection**: Worker spawn now detects when the sidecar process exits before becoming ready and returns an explicit early-exit error instead of waiting for a socket timeout, making PTY backend probe failures faster and easier to diagnose.
- **Reload Kill/Spawn Race**: Session reload now waits for `session_exited` before resolving kill, preventing first-click reload from attaching to a stale PTY and immediately disconnecting.
- **Sidebar Session Actions Alignment**: Reload/close action stack now stays right-aligned in session rows.
- **Location Picker Agent Shortcut Stability**: Agent ordering and keybindings are now fixed in the picker (`Claude=⌥1`, `Codex=⌥2`, `Copilot=⌥3`) instead of reordering on selection changes.
- **Repo Options Keyboard Selection Freshness**: Repo-options keyboard handlers now use up-to-date selection callbacks, so agent changes made while choosing branches/worktrees are reflected in the final session launch.

## [2026-02-21]

### Changed
- **Long-Run Session Review Gate**: Sessions that run for 5+ minutes now finish in a review-required yellow state (`needs_review_after_long_run`) instead of immediately classifying to idle. Classification resumes only after the user visualizes that session (5s stable selection, or immediate when already focused at completion).

### Fixed
- **Review Diff Light Theme Support**: Unified diff editor now follows the app’s resolved dark/light theme, including syntax highlighting, gutters, added/deleted line backgrounds, inline comment widgets, and selection popup styling in light mode.
- **Contributors**: Thanks to @dakl for the PR that delivered theme toggle and light mode improvements.

## [2026-02-19]

### Fixed
- **Claude Working-State PTY Heartbeats**: Claude sessions now emit `working` pulses from the live animated status line (`✻ ... (Xm Ys · ...)`) so green/running state stays accurate during long turns.
- **Claude Final Summary Guard**: PTY state detection now excludes terminal final summary lines (`✻ <verb> for ...`) from working animation matching, avoiding false “still running” signals at turn completion.

## [2026-02-18]

### Changed
- **Unknown State Diagnostics**: Stop-time classification now logs explicit unknown reason codes (for example `transcript_parse_error`, `classifier_error`, and `classifier_unknown_response`) so purple-state transitions can be traced from runtime evidence.
- **Classifier SDK Dependency**: Upgrade `claude-agent-sdk-go` to include first-class `rate_limit_event` parsing and avoid aborting classifier queries on that stream event.
- **Restart Recovery Default State**: Worker session reconciliation after daemon restart now defaults live-running sessions to `launching` (emoji) instead of `working`, unless runtime metadata explicitly indicates `pending_approval` or `waiting_input`.

### Fixed
- **Classifier Flow Cleanup**: Remove daemon-side retry logic that depended on brittle `rate_limit_event` error-string matching, now that SDK parsing handles the event directly.

## [2026-02-17]

### Fixed
- **Terminal Emoji Width**: Emoji and CJK characters are correctly treated as double-width, fixing misaligned columns in status bars and context displays.
- **Login Shell Environment Capture**: PTY sessions now source `.zshrc` when capturing the login shell environment, fixing missing PATH entries (e.g. Google Cloud SDK) that are configured in `.zshrc` rather than `.zprofile`.
- **Session List Ordering Stability**: Daemon session listing now sorts by `label` with `id` as a deterministic tie-breaker, preventing same-label sessions from swapping order between refreshes.

## [2026-02-16]

### Fixed
- **Codex Mid-Turn Idle Regression**: Codex transcript watching now uses turn/tool lifecycle events (`task_started`, `task_complete`, `turn_aborted`, tool call start/complete) to keep active turns in `working` and defer stop-time classification until turn-close quiet windows.
- **Codex No-Output Turn Handling**: Turns that end without assistant output now resolve to `waiting_input` instead of lingering in a stale running state.
- **Codex Watcher Bootstrap Gap**: Codex transcript watchers now bootstrap from a recent transcript tail instead of attaching strictly at EOF, so restored/reopened sessions can still classify to `idle`/`waiting_input` when no new assistant lines arrive.
- **Codex Bootstrap No-Output Guard**: The no-assistant-output `waiting_input` heuristic now requires an observed `turn_start` in the current watcher window, preventing bootstrap-tail truncation from falsely marking long in-progress turns as waiting.
- **Codex Working Animation Liveness**: PTY detector now treats ANSI carriage-return animation frames as `working` heartbeat pulses, and worker backend forwards throttled repeated `working` pulses so active Codex runs can recover quickly from accidental `idle` demotions.
- **Codex Pulse False Positives**: Working pulses now require explicit working-status keywords (`working`, `thinking`, `running`, `executing`) in animated redraw frames, reducing prompt-redraw misclassification as active work.
- **Codex Stop-Time Backend Selection**: Codex sessions now use the Codex CLI classifier path (instead of Claude SDK), matching the agent/runtime used by the session itself.
- **Codex Executable Consistency**: Codex classification now uses the same configured `codex_executable` setting as session launch (with `ATTN_CODEX_EXECUTABLE` env override still taking precedence), avoiding classifier failures when `codex` is not on `PATH`.
- **Codex JSON Mode Parsing**: Codex classifier now treats `--output-last-message` as the primary verdict source and falls back to JSONL `item.completed` parsing, so stderr rollout noise no longer pollutes verdict extraction.
- **Codex JSONL Large-Line Parsing**: Codex classifier JSONL parsing now handles lines beyond scanner token limits, preventing missed verdict/error extraction on large event payloads.
- **Codex Model Fallback**: Codex classifier now attempts configured models in order (default: `gpt-5.3-codex-spark` then `gpt-5.3-codex`) with low reasoning effort, and falls through automatically when the first model is unavailable.
- **Temporary PTY Capture for Work→Stop Debugging**: Worker runtime now records a rolling 90-second PTY stream window (output + input + state transitions) for Codex sessions and dumps JSONL captures automatically on `working -> waiting_input|idle`, plus on exit/shutdown, under `<data_root>/workers/<daemon_instance_id>/captures/`.

## [2026-02-15]

### Fixed
- **Claude Transcript Parsing**: Removed `bufio.Scanner` token-size limitations when reading JSONL transcripts, preventing stop-time classification from erroring and sessions from flashing/sticking `unknown` due to very long lines.
- **Worker PTY Restart Survival**: Worker backend recovery now accepts legacy socket-path filenames and restores prior `socket_path_mismatch` quarantine entries when they match supported formats, improving daemon restart resilience.
- **Worker PTY Recovery Safety**: Socket-path mismatch quarantine no longer unlinks the registry-reported worker socket path, preventing accidental orphaning of live worker sessions.
- **Worker Lifecycle Monitor CPU Spike**: Lifecycle watch no longer relies on socket read deadlines; it blocks on the watch stream and stops by closing the connection, preventing immediate-timeout loops that could peg CPU.
- **Source App Daemon Selection**: Source-built apps now prefer `~/.local/bin/attn daemon` (when it is at least as new as the bundled daemon) so `make install` daemon changes take effect without rebuilding the app.
- **macOS Shortcut Regression**: `Ctrl+W` no longer closes sessions; closing is now `Cmd+W` only (so terminals keep standard delete-word behavior).

## [2026-02-11]

### Changed
- **Source Build Update Checks**: Source-installed app builds now set `source` install channel and skip GitHub release update polling/banner noise, while tagged release builds keep update notifications.
- **Session Startup State**: New sessions now start in `launching` (emoji indicator) instead of immediately showing `working` green, then transition once runtime signals arrive.
- **Classifier Turn Budget**: Claude SDK classifier now runs with `maxTurns=2` for more reliable structured verdict extraction.
- **PTY Backend Visibility in Settings**: Settings now displays the active PTY runtime mode (`External worker sidecar` vs `Embedded in daemon`) so restart-survival behavior is visible in the UI.

### Fixed
- **Release Banner Dismissal**: Added an explicit dismiss control (`×`) for the GitHub release banner and persist dismissal per release version, so a dismissed banner stays hidden until a newer release is published.
- **Worktree Close Cleanup Prompt**: Restored the delete/keep prompt when closing worktree sessions even if an old persisted "always keep" preference exists; "always keep" now applies only for the current app run.
- **Copilot Permission Prompt State**: Copilot numbered command-approval dialogs (for example, "Do you want to run this command?" with `1/2/3` choices) are now recognized as `pending_approval` instead of falling through to stale idle/gray state.
- **Copilot Transcript Pending Latch**: Transcript watcher now tracks unresolved Copilot tool calls and keeps sessions in `pending_approval` while a stalled approval-gated tool call is outstanding, then clears back to `working` on completion.
- **Copilot Mid-Turn Idle Regression**: Transcript watcher now treats `assistant.turn_start`/`assistant.turn_end` as authoritative turn boundaries and suppresses stop-time classification while a turn is open, preventing active Copilot sessions from flashing/sticking gray during ongoing tool work.
- **Copilot Pending Approval Stability**: While Copilot is in `pending_approval`, noisy PTY redraws that heuristically look like `working` no longer override state; pending now clears only when transcript evidence indicates the approval gate has resolved.
- **Copilot Long-Running Tool Stability**: Transcript-based pending promotion now only elevates non-working states (`idle`, `waiting_input`, `launching`, `unknown`), preventing long-running approved tools from being mislabeled as pending approval.
- **Claude Classifier Diagnostics**: When Claude classifier output cannot be parsed into a verdict, daemon logs now include a structured dump of returned SDK messages (or explicit empty-response marker) to diagnose false `waiting_input` fallbacks.
- **Claude Structured Result Parsing Compatibility**: Bumped `claude-agent-sdk-go` to include merged parser fixes on `main` so classifier flows can reliably consume structured/result payload fields from SDK `result` messages.
- **Unknown Classification Handling**: Added explicit `unknown` session state (purple) for transcript/classifier uncertainty or errors; removed implicit fallback to `waiting_input`.
- **Claude Stop-Time Transcript Race**: Claude classification now ignores stale assistant messages that occur before the latest user turn, preventing off-by-one misclassification when the newest assistant response has not flushed to transcript yet.
- **Claude Stop-Time Freshness Guard**: Claude classification now also enforces assistant-message recency relative to the current stop event, so a previous turn cannot be reused when the latest turn has not fully flushed to transcript.
- **Claude Turn-Scoped Classification Idempotency**: Stop-time classification now tracks and de-duplicates by Claude assistant turn UUID, preventing repeated LLM classification on the same assistant message when hooks fire faster than transcript flush.
- **Claude Concurrent Classification De-Duplication**: Added an in-flight Claude turn guard so stop-hook and transcript-watcher triggers cannot classify the same assistant turn concurrently, eliminating duplicate classifier calls for a single turn.
- **Claude Transcript Watcher**: Claude sessions now use transcript-tail quiet-window monitoring (like Codex/Copilot) as a second classification trigger, so delayed transcript flushes still converge to the correct post-turn state even if stop hooks arrive early.
- **Local Install Daemon Restart**: `make install` now always `pkill`s existing daemon processes, restarts `~/.local/bin/attn daemon`, and fails fast if the local daemon process is not detected.
- **E2E Port Cleanup on macOS**: `make test-e2e` now prefers `lsof` on Darwin when clearing stale Vite port `1421`, avoiding noisy `fuser` usage output from incompatible flags.
- **Ownership-Mismatch Worker Reclaim Safety**: Worker registry entries now include daemon owner-lease metadata (`owner_pid`, `owner_started_at`, `owner_nonce`), and recovery now reclaims ownership-mismatched workers only when the recorded owner is provably stale via authenticated worker RPC removal. Conservative quarantine-only behavior remains when ownership cannot be proven stale.

## [2026-02-10]

### Fixed
- **Terminal Cmd+Click Link Open**: Terminal hyperlinks now open directly via Tauri opener for both plain URLs and OSC 8 links, removing an extra warning prompt and fixing links that previously failed to open after confirmation.

### Added
- **Worker PTY Sidecar Runtime (Feature Rollout)**: Add restart-survivable PTY execution by moving session runtime into per-session worker sidecars, with daemon recovery/reconnect flow and embedded-backend fallback for compatibility.
- **PTY Backend Abstraction (Phase A)**: Introduce `internal/ptybackend` with an embedded adapter so daemon PTY flows route through a backend interface instead of directly through the in-process PTY manager.
- **Persistent Daemon Instance Identity**: Daemon now creates and reuses `<data_root>/daemon-id` and includes `daemon_instance_id` in `initial_state`.
- **Recovery Barrier Scaffold**: Daemon now tracks a startup recovery barrier, defers `initial_state` until recovery completes, and returns `command_error` (`daemon_recovering`) for PTY commands during the barrier window.
- **Per-Session PTY Worker Runtime (Phase B)**: Add `attn pty-worker` and `internal/ptyworker` with JSONL RPC (`hello`, `info`, `attach`, `detach`, `input`, `resize`, `signal`, `remove`, `health`) plus atomic worker registry files.
- **Worker Backend Adapter (Phase C)**: Add daemon-side worker backend implementation (`internal/ptybackend/worker.go`) with worker spawn/attach/input/resize/kill/remove routing and registry-based recovery scan.
- **Worker Cleanup TTL Coverage**: Add worker runtime tests to verify exited-session cleanup timing when daemon attachments are absent.
- **Worker Restart-Recovery Integration Coverage**: Add an opt-in integration test that simulates backend restart and verifies recovered worker sessions remain attachable and interactive.

### Changed
- **Protocol Version**: Bump daemon/app protocol version to `28`.
- **Daemon PTY Routing**: PTY command handling (`spawn`, `attach`, `input`, `resize`, `kill`) and startup PTY session reconciliation now route through the backend seam.
- **Backend Selection Defaults (Phase E)**: Worker backend is now the default startup mode; `ATTN_PTY_BACKEND=embedded` remains available as fallback/override.
- **Worker Recovery Reconciliation**: On worker backend startup, daemon now reconciles recovered runtime sessions into store state (create missing live sessions, preserve waiting/approval states, mark missing-running sessions idle).
- **Classifier SDK Runtime**: Upgrade Claude Agent SDK dependency to `v1.0.0-beta`.

### Fixed
- **Worker Backend Selection Ordering**: Daemon instance ID is now initialized before worker backend selection, so worker backend activation is deterministic.
- **Worker Poller Exit Deadlock Risk**: Poller exit callbacks are now asynchronous, preventing re-entrant `Remove()`/`stopPoller()` deadlocks.
- **Attach Stream Deadline Handling**: Worker attach handshake now clears per-RPC connection deadlines before long-lived stream forwarding to avoid premature idle disconnects.
- **PTY Stream Cleanup on Backpressure**: PTY forwarder now closes streams when client outbound buffers overflow, preventing orphaned worker attachments.
- **Worker Stream Backpressure Deadlock**: Worker stream event publishing now handles overflow without blocking indefinitely.
- **Worker RPC Hang Risk**: Worker backend RPC calls now run with context/time bounds to avoid indefinite blocking on stalled sockets.
- **Worker Recovery Ownership Handling**: Ownership-mismatched worker registry entries are quarantined instead of left in the active registry path.
- **Worker Recovery Transient Handling**: Recovery now retries transient worker RPC failures before deferring them and surfaces partial-recovery warnings.
- **Recovery Startup Bound**: Daemon recovery scan now runs with a bounded startup timeout to avoid unbounded barrier delays.
- **Worker Session ID Path Safety**: Session IDs are validated before worker registry/socket path derivation to avoid unsafe path traversal patterns.
- **Reconnect Reattach Race**: Frontend PTY reattach now waits for `initial_state`, avoiding `attach_session` failures during recovery barrier windows.
- **Daemon Identity Reset Hygiene**: Frontend clears PTY runtime caches when `daemon_instance_id` changes to avoid stale stream replay after endpoint identity changes.
- **Daemon Identity Reattach Continuity**: Frontend now preserves the attached-session set across daemon instance changes so terminal streams reattach automatically after recovery.
- **Worker Runtime Observability**: Worker stdout/stderr is now captured to per-session logs under `<data_root>/workers/<daemon_instance_id>/log/`.
- **Worker Session Reattach Idempotency**: Re-attaching an already attached session now closes the previous stream first, preventing duplicate PTY subscriptions and repeated output delivery.
- **Reattach Failure Safety**: PTY re-attach now keeps the existing stream if replacement attach fails, avoiding transient detach/data-loss windows.
- **Recovered Session State Accuracy**: Worker reconciliation now treats recovered sessions with non-running child processes as `idle` instead of incorrectly forcing `working`.
- **Embedded Stream Close Safety**: Embedded PTY stream close/publish path is now synchronized to prevent close/send races during detach and shutdown.
- **Worker Recovery Stabilization**: Startup now performs bounded recovery retries before demoting sessions, reducing false `idle` transitions during transient worker unavailability.
- **Worker Stream Close Boundedness**: Worker stream detach now uses a short write deadline so close/shutdown paths do not hang when the peer socket is stalled.
- **Spawn Failure Worker Cleanup**: Worker backend now terminates and reaps unready worker sidecars when spawn readiness fails/timeouts, preventing orphaned worker processes.
- **Registry Socket Path Validation**: Recovery and lazy session lookup now reject/quarantine registry entries with unexpected socket paths and avoid deleting arbitrary filesystem paths from untrusted metadata.
- **Deferred Recovery Convergence**: Daemon now runs deferred recovery reconciliation after partial startup recovery so stale sessions eventually converge to accurate idle/running state.
- **Forced-Demotion Safety Check**: Session demotion now probes worker liveness signals (registry + PID + managed socket path) to avoid incorrectly idling sessions during prolonged control-plane outages.
- **Liveness Uncertainty Handling**: Ambiguous liveness probe failures now defer idle demotion instead of treating unknown as dead, reducing false idle transitions during transient worker/socket failures.
- **Recovery Demotion Cutoff**: Startup reconciliation now skips idle demotion for sessions updated after recovery began, reducing startup state flapping for freshly active sessions.
- **Recovery Deferred Reconcile Triggering**: Missing worker metadata now triggers deferred reconciliation retries, improving eventual convergence for transient info-read failures.
- **Recovery Clear Sessions Semantics**: `clear_sessions` is now blocked during startup recovery barrier to prevent worker-recovered sessions from immediately reappearing after a clear.
- **Startup Recovery Flow Decomposition**: Daemon startup now delegates PTY recovery/reconciliation into focused helpers, reducing coupling in `Start()` while preserving behavior.
- **Terminal Cmd+Click Link Open**: Terminal hyperlinks now open directly via Tauri opener for both plain URLs and OSC 8 links, removing an extra warning prompt and fixing links that previously failed to open after confirmation.
- **Classifier WAITING/DONE Parsing**: Stop-time state classification now handles multiline/model-explanatory outputs correctly (including responses that start with `WAITING` and then add rationale), preventing false `idle` states when user input is still required.
- **Classifier Structured Output Handling**: Claude classifier requests a JSON-schema verdict (`WAITING`/`DONE`) and consumes structured/result payloads when available, with robust fallback parsing for plain-text outputs.

## [2026-02-09]

### Fixed
- **Dashboard Session Visibility**: Home dashboard now renders `pending_approval` sessions in a dedicated "Pending approval" group, so active sessions waiting on tool/permission approval are no longer hidden.

## [2026-02-08]

### Added
- **Copilot Session Agent**: Add first-class `copilot` session support across protocol, daemon PTY spawn, wrapper launch flow, and session picker/default-agent settings.
- **Copilot Executable Override**: Add `copilot_executable` setting and plumb it through frontend spawn requests, daemon validation, and PTY environment (`ATTN_COPILOT_EXECUTABLE`).
- **Copilot Transcript Parsing**: Add support for parsing Copilot `events.jsonl` (`assistant.message`) in transcript extraction.
- **No-UI Real-Agent Harness Test**: Add opt-in integration harness test that spawns and attaches real agent sessions over daemon WebSocket, streams PTY output, and prints live `session_state_changed` transitions without opening the app UI.
- **Homebrew Formula**: Added `Formula/attn.rb` so `attn` can be installed via Homebrew tap.
- **Homebrew Cask**: Added `Casks/attn.rb` so `attn.app` can be installed via `brew install --cask`.
- **Release Workflow**: Added `.github/workflows/release.yml` to build Apple Silicon macOS release artifacts on tags.
- **Release Script**: Added `scripts/release.sh` and `make release VERSION_TAG=vX.Y.Z` to automate version bump, commit/tag/push, and Homebrew formula refresh.
- **GitHub Release Checker**: App now periodically checks GitHub latest release and surfaces a non-automatic update notice in the UI.
- **Release Docs**: Added `docs/RELEASE.md` with the maintainer release runbook.
- **Agent Availability Detection**: Daemon now checks `claude`/`codex`/`copilot` availability in `PATH` (respecting executable overrides) and publishes `claude_available`, `codex_available`, and `copilot_available` in settings events.

### Changed
- **Classifier Backend**: Add Copilot CLI classifier support (`copilot -p ... --model claude-haiku-4.5`) while keeping Claude SDK classification for Claude/Codex sessions.
- **Classifier Backend Selection**: Classifier backend is now selected by session agent:
  - Claude/Codex sessions classify with Claude SDK (Haiku)
  - Copilot sessions classify with Copilot CLI (Haiku model)
- **PTY Live State Detection**: Extend PTY output state heuristics to Copilot sessions (in addition to Codex) for color/state updates during active runs.
- **Codex/Copilot Turn Completion Source**: Daemon-managed Codex/Copilot sessions now use transcript-tail quiet-window detection (instead of PTY prompt heuristics) to trigger stop-time classification during active sessions.
- **Protocol Version**: Bump daemon/app protocol version to `27`.
- **App Update UX**: Replaced one-click in-app auto-update install with a **View Release** banner that links to GitHub releases.
- **Release Artifacts**: Release workflow now uploads a stable `attn_aarch64.dmg` alias so Homebrew cask can target a fixed latest-download path.
- **Docs IA**: README now includes full install, update, and build-from-source guidance directly (self-sufficient setup instructions), while release procedure lives in `docs/RELEASE.md`.
- **Agent Picker UX**: Location picker and settings default-agent controls now disable unavailable agents and show PATH availability status; PR-open fallback now selects an available agent when the configured default is unavailable.
- **Agent Fallback Persistence**: Availability fallback now applies at runtime for session launch/open flows without silently rewriting the saved default agent setting.

### Fixed
- **Bundled Daemon Preference in App Runtime**: Desktop app startup now prefers the bundled `attn` daemon binary by default (with `ATTN_PREFER_LOCAL_DAEMON=1` opt-in for local dev), preventing stale `~/.local/bin/attn` installs from breaking cask-launched sessions.
- **Cask Runtime Wrapper Resolution**: Daemon-managed session spawn and Claude hooks now use an explicit wrapper path (`ATTN_WRAPPER_PATH`) instead of relying on `attn` being in shell `PATH`, so Homebrew cask installs work without separately installing the formula.
- **Release Artifact macOS Signature Integrity**: Release workflow now re-signs and verifies the built `attn.app`, rebuilds the DMG from the signed app, and replaces uploaded release assets from CI before publishing cask artifacts.
- **Release CI Reliability**: Release workflow now installs `pnpm` before enabling pnpm cache in `setup-node`, and supports manual `workflow_dispatch` retries for existing tags so failed tagged runs can be rebuilt and published entirely from CI.
- **Copilot Stop Classification Path**: Add Copilot transcript discovery under `~/.copilot/session-state/*/events.jsonl` (matched by cwd + recent activity) so Copilot sessions classify on stop without hooks.
- **Copilot Resume Transcript Matching**: When launching Copilot with `--resume <session-id>`, stop-time classification now first checks `~/.copilot/session-state/<session-id>/events.jsonl` before falling back to heuristic cwd/timing discovery.
- **Copilot Classifier Safety Isolation**: Copilot classification now disables custom instructions and avoids tool auto-approval, and runs from an isolated temp cwd so classifier sessions do not contaminate cwd-based transcript matching.
- **Copilot Transcript Selection Robustness**: Copilot transcript discovery now prefers session-state candidates whose `session.start` timestamp is closest to the launched session time, with safe modtime fallback.
- **Session Indicator Reliability**: Remove stale Codex-only "unknown transcript" indicator fallback so Codex/Copilot sessions render normal color-based states in sidebar/drawer.
- **Classifier Audit Logging**: Classifier logs now include full input text and full model output text so classification decisions can be reviewed later in daemon logs.
- **PTY Live-State Stability**: Prompt remnants in recent terminal output no longer force `idle` while new assistant output is still streaming, improving Codex/Copilot working-state transitions.
- **Codex/Copilot State Source-of-Truth**: PTY-derived `waiting_input`/`idle` transitions are now ignored for Codex/Copilot sessions so final idle/waiting colors come from transcript + classifier, reducing noisy false transitions.
- **Session Restore E2E Coverage**: Session restore/reconnect Playwright assertions now validate actual sidebar session state/selection markers instead of removed `state unknown` indicators.
- **Settings Validation Feedback**: Invalid executable settings now surface an explicit UI error toast, and the client re-syncs to daemon settings after validation failure instead of leaving stale optimistic values.
- **Git Status/Review Command Chatter**: Frontend now avoids redundant git-status subscribe/unsubscribe cycles when the active session directory is unchanged, and de-duplicates in-flight branch-diff requests for the same repo directory.
- **Claude First-Turn State Detection**: Stop-time classification now retries Claude transcript reads briefly and falls back to transcript discovery by session ID when the provided path is missing/stale, preventing first-turn empty-transcript misclassification.

### Removed
- **Tauri Updater Runtime Wiring**: Removed updater/process plugin wiring and updater signing requirements from the desktop app release path.

## [2026-02-07]

### Added
- **Daemon PTY Manager**: PTY session lifecycle now lives in Go (`internal/pty`) with spawn, attach/detach, input, resize, kill, scrollback ring buffer, per-session sequence numbers, and UTF-8/ANSI-safe output chunking.
- **Codex Live State Detection in Daemon**: Ported output-based codex prompt/approval heuristics into Go PTY reader path so codex sessions update `working` / `waiting_input` / `pending_approval` without Rust PTY code.
- **Codex Visible-Frame Snapshot Restore**: Daemon now maintains a virtual terminal screen for codex sessions and includes a rendered screen snapshot in `attach_result`, so reconnect/reattach restores what was visible (including alternate-screen UIs) before live stream resumes.
- **PTY WebSocket Protocol**: Added daemon commands/events for terminal transport:
  - Commands: `spawn_session`, `attach_session`, `detach_session`, `pty_input`, `pty_resize`, `kill_session`
  - Events: `spawn_result`, `attach_result`, `pty_output`, `session_exited`, `pty_desync`
- **WebSocket Command Error Event**: Unknown/invalid WebSocket commands now return a structured `command_error` event instead of failing silently.
- **Managed Wrapper Mode**: `ATTN_DAEMON_MANAGED=1` support in the wrapper to skip daemon auto-start and register/unregister side effects when sessions are daemon-spawned.
- **Session Recovery Test Harness**: Added Playwright daemon lifecycle controls (`start/stop/restart`) plus a dedicated session restore/reconnect spec to guard app restart + daemon restart behavior.
- **Real-PTY Utility Focus Regression Coverage**: Added Playwright real-PTY checks for utility terminal keyboard input on `Cmd+T` and after switching sessions away/back.

### Changed
- **Terminal Transport Path**: Frontend terminal I/O now routes through daemon WebSocket PTY commands/events instead of Tauri PTY IPC.
- **Session Persistence Behavior**: App no longer clears daemon sessions on startup; existing daemon-managed sessions can survive UI restart and be reattached.
- **Session Agent Typing**: Protocol schema now models session agent as a strict `claude|codex` enum, with shared normalization helpers for register/spawn/store paths.
- **Restore Scrollback Depth**: Increased daemon PTY replay buffer to `8 MiB` per session and frontend terminal scrollback to `50,000` lines so restored sessions recover much deeper history.
- **PTY Restore Semantics**: Frontend now attempts `attach_session` first and only spawns when the daemon does not already know the session ID, avoiding accidental respawn of missing PTYs after daemon restarts.
- **Daemon Startup Safety**: Daemon now refuses to replace an already-running daemon instance instead of SIGTERM/SIGKILL takeover.
- **Connection Recovery**: Frontend removed daemon auto-restart on WebSocket failure; it now reconnects and surfaces a manual-retry path if daemon stays offline.
- **Upgrade Messaging**: Version-mismatch banner now includes active-session impact guidance for manual daemon restart timing.
- **Unregister Semantics**: `unregister` is now a hard-stop path (terminate process/session resources, then remove session metadata); `detach_session` remains the keep-running path.
- **Spawn Consistency**: Session registration now happens only after PTY spawn succeeds, avoiding temporary/stale session entries on spawn failures.
- **PTY Shell Startup**: PTY spawn now captures login-shell environment (`shell -l -c 'env -0'`) and reuses it for session commands, so daemon-spawned sessions better match the user's interactive shell environment.
- **WebSocket Ordering**: `pty_input` now follows the same ordered command path as other WebSocket commands.
- **Protocol Schema Coverage**: TypeSpec now explicitly models all daemon WebSocket events and reviewer streaming payloads used in runtime.
- **Protocol Version**: Bumped daemon/app protocol version to `26`.

### Fixed
- **Daemon Spawn Wrapper Path Resolution**: PTY-launched sessions now validate candidate `attn` executable paths before invoking them, preventing `fish: Unknown command` failures when a stale or missing binary path is discovered.
- **Utility Terminal Shell Bootstrap**: `Cmd+T` utility terminals now wire input before replaying buffered PTY output, so early terminal capability queries receive responses and interactive login shells (like fish) initialize their prompt correctly.
- **Daemon Socket Detection (Tauri)**: Frontend daemon health/start checks now use `~/.attn/attn.sock` (and `ATTN_SOCKET_PATH` override), matching daemon defaults.
- **Stale Daemon Socket Recovery**: App startup now verifies the daemon socket is connectable (not just present), removes stale socket files, and waits for a live socket before reporting daemon startup success.
- **Persistence Degraded Visibility**: When SQLite open/migrations fail and daemon falls back to in-memory state, the app now receives a persistent warning banner that includes the DB path and points to daemon logs for recovery details.
- **Terminal Output Races**: Buffered PTY output until terminals are ready to prevent dropped initial prompt/scrollback in main and utility terminals.
- **Reconnect Attach Hygiene**: Exited/unregistered sessions are removed from frontend reattach tracking to avoid repeated failed `attach_session` attempts.
- **Exited PTY Cleanup**: Daemon now removes exited PTY sessions from the manager to prevent stale in-memory session accumulation.
- **Login Shell Exec Failures**: PTY spawn now retries with safe fallback shells (`/bin/zsh`, `/bin/bash`, `/bin/sh`) when the preferred login shell cannot be executed (e.g. macOS `operation not permitted`).
- **macOS PTY Launch EPERM**: PTY spawn no longer requests `Setpgid` on Darwin with `forkpty`, fixing `fork/exec ... operation not permitted` for all shells.
- **Daemon PTY Log Noise**: WebSocket command logging now skips high-frequency PTY traffic (`pty_input`, `pty_resize`, `attach_session`, `detach_session`), and expected PTY `session not found` races are no longer logged as errors.
- **SQLite Migration Resilience**: Migration 20 (`prs.host`) is now idempotent when the column already exists, preventing DB-open failure and in-memory fallback that caused session/PR state loss after daemon restarts.
- **Session Restore on App Reopen**: UI session store now hydrates from daemon sessions after initial state, so tracked sessions reappear after closing/reopening the app.
- **Reattach Existing PTYs**: Frontend PTY spawn path now treats `session already exists` as attachable, preventing restore sessions from failing when terminal views reconnect.
- **Session Agent Persistence**: Sessions now persist and restore `agent` (`claude`/`codex`) across daemon/app restarts, including wrapper-registered sessions and daemon-spawned sessions.
- **Session Duplication on Reconnect**: Session lists are now upserted/deduplicated by ID, and daemon re-register/spawn updates emit `session_state_changed` for existing IDs instead of duplicate `session_registered` events.
- **Stale PTY Auto-Respawn**: Restored sessions with missing PTYs no longer auto-create fresh agents with the same ID, preventing confusing "blank restored terminal" behavior and inconsistent close flows.
- **Codex Replay Robustness**: Terminal write path now uses `writeUtf8` when available and surfaces a warning when Codex replay is truncated.
- **Ghost Sessions After Daemon Restart**: Daemon startup now prunes persisted sessions that have no live PTY and surfaces a warning, preventing stale sessions from reappearing after daemon restarts.
- **Empty State Sync on Reconnect**: Frontend now treats missing `sessions/prs/repos/authors/settings` in `initial_state` as empty values, preventing stale UI data when daemon responses omit empty arrays/maps.
- **Utility Terminal Focus After Session Switch**: Selecting a session no longer forcibly steals focus back to the main terminal when that session already has an open utility tab, preventing “blinking cursor but no visible typing” regressions.
- **Utility Terminal Output Restore After Dashboard Roundtrip**: Returning from dashboard/home now re-attaches existing utility PTYs and replays scrollback into the remounted terminal view, so prior output remains visible instead of showing an empty prompt.

### Removed
- **Rust PTY Manager**: Removed `app/src-tauri/src/pty_manager.rs` and PTY Tauri command registrations (`pty_spawn`, `pty_write`, `pty_resize`, `pty_kill`).
- **Rust PTY-Only Dependencies**: Removed `portable-pty`, `base64`, and `nix` from Tauri dependencies.
- **Unused Tauri Greeting Command**: Removed unused Rust `greet` command wiring.

---

## [2026-02-05]

### Added
- **Review Panel Harness Coverage**: New Playwright harness spec validates non-blocking review loading, failed remote sync fallback, and selection persistence across background refreshes.

### Changed
- **Review Panel Remote Sync**: Opening review now shows branch diff from local refs immediately, then refreshes in the background after remote fetch completes.
- **Review Panel Sync Feedback**: Header now shows `Syncing with origin...` during background refresh and a non-blocking warning when remote sync fails.

### Fixed
- **Fork Worktree Naming**: Creating a fork worktree from inside an existing worktree now resolves to the main repo before generating branch/worktree paths, so custom names like `fun` no longer get appended to an existing generated suffix.

---

## [2026-02-02]

### Added
- **PATH Recovery for GUI App Launches**: New `pathutil` package ensures external tools like `gh` can be found when app is launched from Finder/Dock (macOS only)

---

## [2026-02-01]

### Changed
- **Location Picker Search**: Directory search now uses "contains" matching instead of "starts with", so typing "proxy" matches "metadata-proxy"
- **Location Picker Sort Order**: Directories starting with the search term appear first, followed by directories that contain it elsewhere
- **Location Picker Navigation**: Arrow key navigation now scrolls the selected item into view

---

## [2026-01-31]

### Added
- **Multi-Host GitHub Support**: Discover authenticated gh hosts and poll PRs across github.com + GHES
- **Host Badges + Connected Hosts**: Show host badges when a repo spans multiple hosts and list detected hosts in Settings
- **Mute by Author**: Hide all PRs from specific authors (e.g., dependabot, renovate)
  - 👤 button on PR rows to mute author (🤖 for bot authors)
  - Muted Authors section in Settings to view and unmute
  - Undo toast supports author mutes

### Changed
- **PR ID Format**: IDs now include host prefixes (e.g., github.com:owner/repo#123) for correct routing
- **PR Actions Routing**: Approve/merge/fetch details route by PR ID to the correct host
- **GitHub CLI Requirement**: Requires gh v2.81.0+ for host discovery

### Fixed
- **Per-Host Rate Limits**: Rate limiting is isolated per host so one host doesn't block others
- **PR Detail Refresh**: Detail refresh runs per host to avoid cross-host mixups

### Removed
- **GitHub Env Overrides**: `GITHUB_API_URL`/`GITHUB_TOKEN` configuration removed (gh discovery only)

---

## [2026-01-19]

### Added
- **PRs Panel Harness**: Playwright test harness for the dashboard PRs panel
- **PRs Harness Scenarios**: Additional test cases for PR action wiring and error flows (fetch details, missing projects dir, fetch remotes, worktree creation)
- **Default Session Agent Setting**: Configure Codex/Claude in Settings and use it for PR opens
- **Claude Default Agent**: Default to Claude when no session agent setting exists

### Fixed
- **Open PR Worktrees**: Fetch missing PR branch details on demand before creating worktrees
- **macOS PATH Recovery**: Rebuild PATH via `path_helper` for Finder-launched daemon so `gh`/`git` are available
- **Fetch Remotes Errors**: Surface underlying git error details when fetch fails
- **Projects Directory Fallback**: Resolve repos one level deeper under the projects directory when needed
- **Repo Safety Checks**: Validate git worktree status and prefer matches whose `origin` repo name matches the PR repo
- **PR Title Links**: Open PR URLs from the dashboard title click
- **PTY Mock Detection**: Use Tauri runtime detection to avoid accidental mock PTY sessions

---

## [2026-01-17]

### Added
- **Mock PTY Mode**: Optional PTY stub for tests and development when real agent terminals aren't available

### Fixed
- **Session Agent Persistence**: "New session" agent choice (Codex/Claude) now saves in daemon settings so it survives app restarts

### Changed
- **Review Mode**: Review panel now opens as a full-screen focus view with animated transition and clearer keyboard dismissal

---

## [2026-01-06]

### Added
- **Won't Fix Action**: New comment action for marking comments as "won't fix"
  - Mutually exclusive with Resolved (setting one clears the other)
  - Visual indicator with amber styling
  - Available in both Review Panel and reviewer agent
- **Markdown Support**: Comment content now renders Markdown
  - Supports code blocks, links, lists, bold/italic, blockquotes
  - Uses ReactMarkdown for saved comments, marked for CodeMirror widgets
- **Session Agent Picker**: Choose Codex or Claude when starting a new session
  - Codex is the default selection
  - Keyboard shortcuts for quick switching
- **PTY State Detection**: Infer session states from PTY output for non-hook agents (e.g. Codex)

### Changed
- **PR-like Branch Diff**: Review Panel now shows all changes vs origin/main instead of just uncommitted changes
  - File list shows all files changed on the branch (committed + uncommitted)
  - Diffs compare against base branch, not HEAD
  - After committing, panel still shows all branch work
  - Files with uncommitted changes marked with indicator
  - Auto-fetches remotes before computing diff
- **New Session Agent**: The Codex/Claude selection now persists across app restarts
- Default to Codex for in-app sessions while testing

### Fixed
- **Font Size Shortcuts**: Cmd+/- no longer loses collapsed regions or comments
  - Added fontSize to effect dependencies so decorations rebuild after editor recreation
- **Font Size Scaling**: Comment UI elements now scale with font size changes
  - Author badges, action buttons, textarea, collapsed regions all respect zoom level
- **Git Status Parsing**: Fixed bug where file paths were truncated in uncommitted changes detection

---

## [2026-01-05]

### Added
- **Reviewer Agent**: AI-powered code review using Claude Agent SDK
  - Streams tool calls in real-time as agent reviews code
  - MCP tools: `get_changed_files`, `get_diff`, `list_comments`, `add_comment`, `resolve_comment`
  - Re-review context: agent sees previous comments and their resolution status
  - "Resolved by Claude/you" badges on comments
- **Selection Actions**: Select code in diff to send to Claude or add comment
  - Popup appears on text selection with "Send to Claude" and "Add Comment" buttons
- **Clickable File References**: File paths in reviewer output are clickable
  - Supports backtick-wrapped filenames, table entries, and suffix matching
  - Clicking jumps to file diff and scrolls to relevant line
- **UI Improvements**:
  - Auto-scroll review brief as content streams in
  - Font size persists across sessions
  - Animated progress line during review
  - Centered loading spinner

### Fixed
- **Comment Interaction**: Keyboard events in comment textarea no longer trigger panel shortcuts
- **Tool Call Navigation**: Clicking add_comment tool call switches to correct file and scrolls to line
- **Cursor in Read-only Editor**: Cursor no longer appears in diff view

---

## [2026-01-04]

### Added
- **Reviewer Agent Foundation**: Phase 3 implementation
  - Walking skeleton with daemon integration
  - Mock transport for testing without real Claude API
  - Resolution tracking via MCP tools

## [2026-01-03]

### Added
- **UnifiedDiffEditor**: New diff component replacing DiffOverlay
  - Deleted lines are real document lines (not DOM injected)
  - Single comment mechanism works for all line types
  - Visual hunks mode with collapsible unchanged regions
- **Keyboard Shortcuts**: `⌘Enter` to save, `Escape` to cancel comments
- **Component Test Harness**: Playwright-based testing for CodeMirror components
  - Real browser environment for accurate DOM testing
  - Mock API for isolated component testing

### Fixed
- **Daemon Race Condition**: flock-based PID lock prevents multiple daemons
- **Scroll Position**: Preserved when saving/canceling comments
- **Editor Performance**: Eliminated flash on comment state changes
- **Deleted Line Comments**: Now appear at correct position in diff

---

## [2026-01-02]

### Added
- **Review Panel**: New full-screen diff review interface
  - File list with "NEEDS REVIEW" and "AUTO-SKIP" sections
  - CodeMirror 6 with One Dark theme for syntax highlighting
  - Unified diff view with clear red/green highlighting
  - Auto-skip detection for lockfiles (pnpm-lock.yaml, package-lock.json, etc.)
  - Hunks/Full toggle to collapse unchanged regions
  - Keyboard navigation: `j`/`k` navigate, `]` next unreviewed, `e`/`E` expand
  - Font size controls: `⌘+`/`⌘-` zoom, `⌘0` reset
  - Entry point: "Review" button in Changes panel header
- **Inline Comments**: Add comments on any line in the diff
  - Delete button for removing comments
  - Correct positioning for deleted line comments
