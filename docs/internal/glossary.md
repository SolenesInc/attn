# Glossary

The glossary is attn's domain model, in the sense of domain-driven design.
In a text or on a screen, the last word of a name may stand alone where its
place makes the meaning clear, as in "Your turn" over the agents that wait
for the user.

```text
profile                 a separate world for the user's work; like a tenant
├─ desktop (1..n)
├─ flow (1)
├─ ledger (1)
├─ crew member (0..n)   at most 1 is the chief
├─ bot (0..n)
├─ automation (0..n)
└─ garden (1)
```

```text
desktop                 one arrangement of tiles; like a macOS Space or a
                        virtual desktop
├─ Home desktop (at most 1 per profile)  the desktop of the module screens
│                       attn, Sessions and Pull requests; like a phone's home
│                       screen. It shows only while modules are on
├─ tile look (1)        island tiles: rounded, with gaps between them, like
│                       gaps in a tiling window manager; or flush tiles: edge
│                       to edge. Home always has island tiles
├─ tile (0..n)          one rectangle on a desktop; like a tile in a tiling
│  │                    window manager
│  ├─ terminal tile     shows 1 terminal
│  ├─ browser, markdown, seed, editor or artifact tile
│  ├─ tile method (0..n)  something an agent or a person can ask the tile to
│  │                    do, such as going to a page; like an RPC method
│  └─ tile event (0..n)  something the tile reports when it happens, such as
│                       a file being picked; like a pub/sub event
├─ desktop row (1)      the desktop's columns in order, left to right; like
│  │                    the columns of a scrolling window manager
│  └─ column (0..n)     one tile, or a stack of tiles one above the other
└─ shelf (at most 1)    the strip in the title bar that names the row's columns,
   │                    or the module screen picked to stand there
   ├─ entry (1..n)      one column on the shelf; like a tab
   └─ count (0..2)      the entries folded away at one end of the shelf; like
                        "+3 more"
```

```text
review document         a markdown file in which an agent presents a change
│                       to the user; like a pull request's description and
│                       diff in one. A markdown tile shows it
├─ frame (1)            how the tile lays it out: brief (top to bottom),
│                       walkthrough (stop by stop beside the file) or map
│                       (a sequence diagram as the contents)
├─ snapshot (1)         the files at base (where the change starts), head
│                       (when the agent presented) and now
├─ stop (0..n)          lines of one file at head, shown as they are now
│  │                    with the change from base; like a hunk
│  └─ agent note (0..n) the agent's note on a line; one can mark the place
│                       to look
└─ review (0..n)        what the user sends: notes, questions, edits and 1
                        verdict (approve, request changes or comment); like a
                        pull request review
file view               a whole file opened from a review, with its change
code navigation         definition, uses and type of a name, answered by a
                        language server on the machine that holds the file
```

```text
module                  an extension to one profile, declared by module.toml
│                       (from Git, a folder, attn or a plugin), adding module
│                       screens, data, commands and programs; like a plugin
├─ module version (0..n)  one saved copy of the module's files and its source;
│                       like a commit. Undo runs the version that ran before it
├─ module screen (0..n) what a module shows: drawn by a Luau script, or
│  │                    by attn from a surface
│  ├─ screen place (1)  where attn shows the module screen: a tile, the
│  │                    sidebar, the title bar, the shelf or a chat; like a
│  │                    mount point
│  ├─ screen subject (at most 1 per tile, chat card or ask panel)  what a
│  │                    module screen is open for, such as one file or agent;
│  │                    like the file in an editor tab
│  └─ surface (0..1)    a surface written by a module program to module data
├─ module data (0..n)   values of any shape that attn keeps for the module;
│  │                    like a document
│  └─ keyed list (0..n) a list in module data where each item has a key;
│     │                 attn sends, sorts and redraws one item at a time
│     └─ order function (0..1)  module code that gives an item its
│                       position, or nil to hide it; like a sort key
├─ module command (0..n)  a named action that a caller asks the module to do
│  └─ module command run (0..n)  one call to the module command, tracked by
│     │                 a run id
│     └─ command outcome (1)  how the module command run ended: ok, refused
│                       or unknown, with a reason
└─ module program (0..n)  a process the module declares; attn starts,
                        restarts and stops it; like a service
built-in module         a module that ships inside attn, such as Sessions; it
                        follows attn's updates as version 0 until a custom
                        version is installed, and restore returns to version 0
app                     a module screen whose screen place is a tile, opened
                        from Home or the palette
file opener             what opens a file type, such as .csv, in a profile: a
                        module screen, an editor tile or the system's app;
                        like an OS file association
surface                 a tree of built-in UI nodes that attn draws; like a
│                       DOM. Either a session surface (owned by one session)
│                       or a module screen's surface (backed by module data)
└─ node (0..n)          one built-in UI element on a surface, such as a card,
                        field or button, with an id, properties and child
                        nodes; like a DOM element
```

```text
attn doc                a structured document (.attndoc) stored as canonical
│                       JSON for a seed, a note, or a converted file; like a
│                       block document (such as a Notion page). Distinct from
│                       a markdown file and from attn's SQLite document store
└─ block (0..n)         one typed node with a stable id, such as a heading,
   │                    paragraph, list item, todo, table cell, callout,
   │                    column, toggle, code block or raw markdown
   ├─ block (0..n)      a nested child block, such as a list item or table cell
   └─ text run (0..n)   one span of text inside the block, with optional
                        inline marks such as bold, code, link, seed or doc
```

```text
terminal                one PTY process, shown in a terminal tile or
                        inside something else, such as an ask
├─ runs 1 harness or 1 shell
├─ host (1)            the machine it runs on; stored as a machine id, and
│                      omitted on the wire when it runs on the home's machine
└─ offline             its host is unreachable (bridge lost or refused);
                       typing is not sent
harness                 an agent program that attn runs: Claude Code, Codex,
│                       agy, OpenCode, Pi, attnx, or one a plugin registers.
│                       It says who the agent is: id, name, mark, account,
│                       skills folder
├─ adapter (1..2)       the code that runs the harness in one session kind:
│  │                    the program, the launch options, how state is
│  │                    reported, how attn's tools arrive. A harness has a
│  │                    terminal adapter, a chat adapter, or both
│  ├─ harness command (at most 1)  the command a chat adapter starts for its
│  │                    harness, such as codex-acp or claude
│  ├─ harness definition (at most 1)  the data that tells a chat adapter
│  │                    how to run the harness command: command, arguments,
│  │                    environment
│  └─ chat mapper (1 per protocol)  the part of a chat adapter that turns
│                       one protocol, ACP, stream-json or attnx serve, into chat log
│                       entries; like a codec
└─ offered              enabled for new sessions (for a harness behind a
                        feature, turned on), whether installed or missing
model                   the AI model a harness runs
├─ tier (at most 1)      the intelligence a task needs: light, standard or deep
└─ effort (at most 1)    how much reasoning the model uses
link                    a connection attn holds to a harness besides its
                        terminal, such as the shared Codex app-server; a
                        session uses the link of its current conversation
harness host            the one process on a machine, beside the PTY host,
│                       that runs every chat's harness command, keeps their
│                       pipes open, and writes each one's journal. It holds no
│                       chat logic
└─ harness journal (0..n)  the harness host's append-only file for one
                           harness command: every line to and from it, in
                           order
agent                   a harness that runs in a terminal or a chat, which the
                        user talks to; like a coding agent
├─ session (1 at a time)
└─ agent state (1)      what the agent is doing now; like a presence status
   ├─ launching         starting up
   ├─ working           busy
   ├─ waiting           done; waits for the user's input
   ├─ needs approval    blocked on a prompt the user must answer
   ├─ scheduled         will continue by itself at a set time
   ├─ idle              nothing to do
   ├─ recoverable       stopped; attn can bring it back
   └─ unknown           attn cannot tell; it may be an error
session                 attn's record of one conversation in one profile; like
                        one chat in a chat app's history
├─ kind (1)             the session kind: terminal, where the harness draws
│                       its own UI in a terminal, or chat, where attn draws a
│                       timeline from its chat log. It never changes. It
│                       decides the tile: a terminal tile or a chat tile. A
│                       chat's conversation has server lifetime; a terminal's
│                       has either lifetime
├─ short id (1)         ag- and 6 characters, computed from the session's id;
│                       people and agents read and type it; like a short
│                       commit hash
├─ conversation (1)     the chat history. A terminal's is its harness's own; a
│                       chat's is its chat log, and each harness that ran the
│                       chat keeps its own session of it
│  ├─ lifetime (1)      where the conversation runs: in its terminal's process,
│  │                    or in a server that outlives the terminal
│  └─ subagent (0..n)   a helper the agent starts inside the conversation; its
│                       work counts as the session's. Claude Code's and Codex's
│                       subagents; like a function call
├─ terminal (0..n)      the terminals showing it; a terminal shows 1 session
│                       at a time; when its agent moves to another
│                       conversation (/clear, /new, /resume, Codex /agents),
│                       the terminal shows that conversation's session
├─ worktree (at most 1) the git worktree the agent works in; several
│                       sessions can share one
├─ launch (at most 1)   the start of a session, from when its tile shows
│  │                    until its terminal starts; like a build's progress
│  └─ step (1..n)       one part of a launch, such as reaching a machine,
│                       making the worktree or starting the terminal
├─ stake (at most 1)    the seed the delegation assigned to the session. The
│                       session tends that seed and reports there; like an
│                       assignment
├─ vent (0..n)          an agent's report of a problem they had; like a bug
│  │                    report
│  ├─ attn vent         about attn itself; only these can go to attn's
│  │                    maintainers
│  └─ tool vent         about the agent's other tools, such as skills, CLIs
│                       and harness permissions; stays on this machine
└─ monitor (1 while live)  watches the session's agent on the machine it
                           runs on, and keeps its live state: state,
                           attention turn, cost, PR links
chat                    a session that attn shows as a timeline instead of a
│                       terminal, and records in a chat log; like a
│                       conversation in a chat app
├─ chat log (1)         attn's own record of the chat, in SQLite, in commit
│                       order: its entries, the messages for the agent, and
│                       what attn still has to send them
├─ chat task (0..n)     one piece of attn's own work on a chat, stored in the
│                       chat log with its last step; like a durable job
├─ chat request (0..n)  a command a client sends about a chat, stored with its
│                       id and outcome
├─ chat failure (0..n)  the record of why an agent run or a chat task ended
│                       without success: kind, sentence, raw details, next
│                       steps
└─ timeline (1)         the rows that show a chat to the user, made from the
   │                    chat log; like a rendered transcript
   └─ timeline row (0..n)  one item in a timeline, such as a message, a tool
      │                 call, a notice or a chat card
      ├─ work row       finished steps folded into 1 summary row that the user
      │                 can unfold. It holds tool calls and reasoning. A
      │                 bot's own chat has none
      └─ chat card      a module screen placed in the chat by an agent or by
                        attn
```

```text
ledger (1 per profile)  every session, live and closed; like a history
├─ session (0..n)
│  ├─ live              its agent runs in a terminal
│  │  └─ hidden         live over its link, but no tile shows it; like a
│  │                    minimized window
│  └─ closed            ended; the history stays
└─ kept conversation (0..n)  attn's own copy of a conversation that its
                             harness would delete; like an archive
resume                  brings a closed session back as itself, in a tile;
                        like /resume in the harness
session close           ends a live session: its terminal goes away and the
                        session is closed. A crew member's close is one kind
forget                  deletes attn's copy of a conversation
```

```text
address                 who an item is for: a session or a mailbox
├─ mailbox              crew member, chief or seed tender; like a shared
│                       mailbox (support@) that whoever holds the job reads
├─ inbox (1)
│  └─ item (0..n)       peer message, seed update, user input,
│     │                 PR watch update or notice
│     ├─ voice (1)      whose words the item carries: the user's, for user
│     │                 input and a peer message sent as the user, or attn's;
│     │                 like the From line of an email
│     └─ turn use (1)   how a working agent takes a peer message
│        ├─ turn queue  the message waits for the running agent turn to end,
│        │              or joins an agent run in overtime at its next step;
│        │              the default; like a queued message in a chat app
│        ├─ steer       joins the running agent turn at its next step
│        └─ interrupt   stops the running agent turn; the message starts the
│                       next one
└─ ask (0..n)           a question an agent sends the user, who answers in
                        their own time; like a decision request. An ask with
                        no question only tells the user something; like a
                        notice
   ├─ seed (at most 1)  the work the ask is about; the ask is addressed to
   │                    the seed's tender
   ├─ question (0..n)   pick one, pick any, or write an answer
   ├─ default place (1) the asking session's machine and folder; a link in
   │                    the ask that names no machine points there
   ├─ reference (0..n)  a file a link names, or a folder a code block names,
   │                    resolved to its machine when the ask opens; like a
   │                    resolved link. Written as a machine path
   ├─ artifact (0..n)   a web page an agent published to the home that the
   │                    ask links to; each publish of new bytes adds a
   │                    version; like a hosted prototype. A link to it in
   │                    an ask opens it in the Asks panel; elsewhere, in an
   │                    artifact tile beside the tile that holds the link
   ├─ terminal (0..n)   a shell the ask holds in place of a tile; it ends when
   │                    the ask closes
   ├─ answer (at most 1) the user's reply, typed into the conversation of
   │                    the ask's addressee, or of the chief when no agent
   │                    holds that address, as the user's message; a seed
   │                    also keeps it as a note
   ├─ dismissal (at most 1) the user closing an ask with no question without
   │                    a reply; like dismissing a notification
   └─ stranded          an open ask whose answer no agent would get: the
                        asking session closed, or nobody tends its seed and
                        no tender resume would bring its tender back; like
                        an orphaned ticket
ring                    a prompt that delivers an agent's unread items: the
                        items in the user's voice, together; a peer message
                        with a turn use, alone; otherwise a line that tells
                        of the rest, like a push notification
quick capture           a quick message (with optional attachments) the user
                        sends from outside attn: to chief or crew with a global
                        shortcut, or to any session through a paired sender
                        or a phone's share sheet; like macOS Quick Note
client                  an external program the user paired with one profile in
│                       the app; like an OAuth client
├─ paired sender        a client allowed to send quick captures as the user
│                       with attn send and to make model calls
└─ MCP client           a client allowed to read and drive the profile's
                        sessions and garden over attn's external MCP endpoint
model call              one request attn sends to a model outside any agent
                        session, for a task: one of attn's own, or a paired
                        sender's; like an API request. Each has a task, a
                        cost and a cost source: reported, priced or unpriced
agent model call        one request that an agent sends to its model inside
                        an agent run; only attnx reports them
model call spare        a harness process that attn starts before a model call
                        exists, to answer the next one; like a warm standby
```

```text
flow (1)                  how the user works with attn and their agents:
                          what asks for attention and how they move to it
├─ attention queue flow   attn brings the next attention turn to the user;
│                         like working an inbox to zero
└─ desktop flow           the user goes to their agents on their desktops;
                          like spatial work across macOS Spaces
attention queue           agents outside the automations queue, in order of
                          the attention they are owed
├─ attention turn (at most 1 per agent)  attention that an agent is owed;
│                           opens at an agent stop, or when the agent asks
│                           (attn turn open)
└─ attention supervisor     looks after stopped and waiting agents for the user:
   │                        judges whether an agent's attention turn opens now,
   │                        from facts and its last message, and messages the
   │                        agent or its dispatcher first when that can settle it
   ├─ checkpoint (0..n)     a moment the supervisor judges one agent
   ├─ facts (1 per checkpoint)  what attn knows of the agent at that moment:
   │                        state, what will start it again, delegates, seeds,
   │                        PR watches and its automation
   ├─ supervisor verdict (1 per checkpoint)  open, quiet or finished, and
   │                        the decider (a rule or a model) that gave it
   └─ finished mark (at most 1 per agent)  the supervisor's mark that an agent
                            has nothing left to do; like a "done" label. The
                            user's settle then closes the agent
automations queue         a second attention queue: the automation runs of an
                          automation whose join_queue is off, and the agents
                          delegated from them; like a low-priority inbox
agent stop                the agent leaves working for waiting, idle or
                          scheduled when they finish with a prompt; like the
                          harness's Stop event
agent run                 an agent's work from the moment they go working to
│                         their agent stop or the close of their session; an
│                         approval wait does not end it
└─ agent turn (1..n)      the work that one input starts, such as a message
                          or a ring, until the agent finishes with it; like
                          a turn in a conversation. A message that steers
                          joins it; a queued one starts the next, in the
                          same agent run
overtime                  the state of an agent run that has lasted past a
                          time limit; ends with the agent run; like a
                          long-running job
grace period              the start of an agent turn, in which a harness that
                          can hold the user's words holds them for the agent
                          turn's end; a refused agent stop ends it early
notification run          an agent run that attn's own input started, such as
                          a ring; with quiet notifications its agent stop
                          opens no attention turn
notice run                a notification run whose ring delivers only notices
                          from the attention supervisor; its cost is counted
                          apart from the supervisor's model calls
snooze                    puts off an attention turn until a set time
unsnooze                  ends a snooze early
```

```text
garden                  a profile's issue tracker
├─ bed (0..n)           a group of seeds that the user makes; like a project in
│                       an issue tracker
├─ lens (1)             which open seeds the garden list shows: Now, Triage or
│                       All; like a preset filter
└─ seed (0..n)          a ticket
   ├─ seed state (1)    planted, growing, parked, harvested or withered
   ├─ pulse (at most 1)  one line that says where the seed stands; like a
   │                    status line
   ├─ seed (0..n)       a subtask
   ├─ tender (at most 1)  the assignee: the session or crew member
   ├─ authorization (at most 1)  the user's instructions for the seed: the
   │                    steps agents take beyond the project's guidance
   │                    without asking, and the steps they stop before
   ├─ wait (at most 1)  the tender waits until a deadline, or until an event
   │  │                 about the seed ends the wait first, and keeps the claim;
   │  │                 like a ticket in a Waiting status with a due date
   │  ├─ wait note (1)  what the tender says to do next; like a note you
   │  │                 leave yourself before a break
   │  └─ condition (0..n)  an event that ends the wait early, such as another
   │                    seed closing
   ├─ watcher (0..n)    a session or crew member that follows the seed and
   │                    its subtasks; like a watcher on a ticket
   ├─ log entry (0..n)  a line in the ticket's log: a note, move, link, edit,
   │  │                 check, answer or authorization; like an entry in a
   │  │                 ticket's history
   │  └─ note           a log entry someone wrote; like a comment
   ├─ check (0..n)      something the seed must prove, numbered like C1; like
   │  │                 an acceptance criterion
   │  ├─ report (at most 1)   the proof someone recorded for it
   │  └─ check verdict (at most 1)  confirmed or rejected
   ├─ seed file (0..n)  a file in the seed's folder; like an attachment on
   │                    a ticket
   └─ edge (0..n)       blocks or discovered-from
tend                    claim a seed; like assigning a ticket to yourself
tender resume           attn resumes the closed session that tends a seed when
                        the seed's wait ends, or starts a session for the crew
                        member that tends it, to read the seed's items; like
                        paging whoever is on call
seed bookmark           where a seed read stopped; a read --since a seed
                        bookmark returns only what was saved after it
plot                    an epic: a seed with child seeds
shared check            a check on a plot that every seed under it proves
packet                  an epic template
```

```text
crew member             an agent with a permanent identity
├─ charter (1)          who the member is and what they are responsible for
├─ member home (1)      the folder with the charter and the letters
├─ launch desktop (1)   the desktop where their sessions start
├─ letter (0..n)        what one of the member's sessions leaves for their
│                       next sessions; like a shift handoff
└─ session (at most 1)  the member's current session
chief                   the crew member that coordinates one profile
in session              the member has a session
between sessions        the member has no session
start                   attn starts a session for the member
mail-started session    a session attn started because items arrived for the
                        member without the user
member close            the member files a letter and its session ends
apply                   puts a member's saved settings into their current
                        session
```

```text
bot                     a permanent agent the user can message at any time;
│                       like a personal assistant. Unlike a crew member, they
│                       have no sessions to start or close
├─ bot profile (1)      their name and description; like a bio
├─ instructions (1)     the text that says how the bot works; like a system
│                       prompt. The user or the bot writes it, and attn gives
│                       it to the bot
├─ skill (0..n)         the recipe for a task that comes back, as a folder of
│                       files in their bot folder. The user or the bot writes
│                       it, and only the bot uses it; the format is that of a
│                       coding agent's skill (SKILL.md)
├─ memory (1)           what the bot keeps of what the user told it, as
│  │                    facts. Each conversation of the bot starts with it,
│  │                    or with its newest facts when it is long, and the
│  │                    bot searches it for the others
│  └─ fact (0..n)       one thing the user told the bot, in one sentence. One
│                       that the bot saved rests on the user's own words, and
│                       one that the user wrote has none. A fact in doubt also
│                       has later words that may change it, until the user
│                       settles it
├─ bot version (0..n)   one saved copy of their description, their
│                       instructions, one skill or one fact; like a revision.
│                       Each of them counts its own versions, and a revert
│                       saves a new one
├─ bot chat (1)         their one chat with the user; like a direct message.
│                       It closes only when the bot is removed
├─ routine (0..n)       an automation the bot runs on a schedule or once at a
│  │                    set time; like a scheduled task
│  └─ routine chat (at most 1)  the chat where the bot runs the routine, apart
│                       from the bot chat; like a background job's log
├─ bot page (1)         the tile with their bot profile, instructions,
│                       memory, skills, routines and workers, opened beside
│                       the bot chat; like a contact card
└─ bot folder (1)       the folder in the profile where the bot works; like a
                        working directory. It stays when the bot is removed
```

```text
automation              a saved prompt or shell command that attn runs on its
                        own: a prompt in a session, as a message to a crew
                        member, or as a bot's routine; a command with no
                        session
├─ trigger (1)          a schedule or an event, like a PR review request
│  └─ guard (at most 1) a shell command that decides whether a due tick starts
│                       an automation run
├─ launch desktop (at most 1) the desktop where its sessions start
├─ member (at most 1)   the crew member whose mailbox gets each automation
│                       run's message
├─ bot (at most 1)      the bot whose routine this automation is; each
│                       automation run goes to the routine chat
├─ command (at most 1)  the shell lines that each automation run carries out,
│                       with the folder they run in and their time limit
├─ continuity (1)       which session takes the next occurrence:
│                       a new one each time, one per subject, or one only
└─ occurrence (0..n)    one time the trigger fires
   └─ automation run (at most 1)  the work that attn starts for one occurrence
      └─ session (at most 1)
```

```text
delegation              one agent starts another agent to work on a seed
├─ seed (1)             the work
├─ role (at most 1)     a way of working for one type of work:
│                       instructions, harness, model and effort
├─ dispatcher (1)       the session that started the delegation
└─ delegate (1)         the session that does the work
handover                a new session takes over a seed and its claim
```

```text
instance                a daemon, an app and a data folder under one name;
                        like a separate install. Production has no instance
                        name.
└─ outbox (1)           the telemetry attn keeps for upload; like a mail
                        outbox
```

```text
attn                    the command that users and hooks run; like a thin
                        client. It starts attnd for what it cannot do itself
attnd                   the program that runs the daemon;
                        like a server binary. It installs beside attn
```

```text
home                    the main daemon, which holds the user's state; like a
│                       server. The user's app connects to it directly, or
│                       through the daemon on the app's machine when that
│                       machine dials the home
├─ home id (1)         names the home apart from the daemon that runs it;
│                      outposts stay paired to it when another daemon runs the home
├─ bridge (0..n)       a connection through the user's ssh to one outpost; the
│                      home dials the outpost, or the outpost dials the home
│  ├─ bridge state (1)
│  │  ├─ connecting    the home is dialing the outpost
│  │  ├─ connected     heartbeats arrive (every 0.5 s)
│  │  ├─ stalled       no heartbeat for 3 s on an open connection; usually clears
│  │  ├─ lost          no heartbeat for 60 s, or no connection; the side that
│  │  │                dials redials
│  │  └─ refused       ssh refused authentication or a host key, or attn
│  │                   refused the outpost's identity or build
│  └─ outpost (1)     a remote daemon paired to that home
├─ machine (1..n)      a computer that runs one of the home's daemons: the
│  │                   home's own, or an outpost's; like a node in a cluster
│  ├─ capacity (1)     what the machine has: cores, memory, OS and architecture
│  ├─ vitals (1)       what the machine uses now: busy cores, load, available
│  │                   memory, pressure and free disk; like a metrics sample
│  ├─ health (1)       one word the home derives from the vitals and the bridge:
│  │                   ok, busy, strained or unreachable; like a health check
│  └─ process (0..n)   a program that runs on the machine; like a row of ps
│     └─ owner (at most 1)
│                      the session or terminal whose shell the process descends
│                      from, or attn itself; none when attn did not start it;
│                      like a process group
├─ Home Gateway (1)    the API a home serves to its paired phones; like a
│                      backend API
└─ cloud link (at most 1)
                       the home's connection to its Cloud Relay
courier                 carries 1 thing that changes, from the daemon on the
│                       machine that has it, to 1 window or phone; it numbers
│                       what it sends, sets the pace and resumes after a
│                       drop; like a tracked delivery
└─ load (1)             what it carries; today, only a chat's timeline
machine path            `<machine>:<path>`, a path on one machine; like scp's
                        host:path

Attn Cloud              the hosted service that connects phones to homes
└─ Cloud Relay (1 per home)
                        passes traffic between a home and its phones and cannot
                        read it; like a TURN server

phone                   an app paired with one or more profiles; like a mobile
│                       client
└─ phone pairing (1..n) connects 1 phone to 1 profile
pairing code            the QR code that creates a phone pairing; works once
relay token             a value derived from a pairing code that gets a phone
                        through the Cloud Relay while pairing

setting                 a daemon option, read and set with attn settings
├─ home setting         the home decides it; outposts keep a read-only copy
├─ machine setting      each machine decides its own, like its harness paths
└─ feature (0..n)       a home setting that turns on a feature still in rollout;
                        like a feature flag
```

```text
window (1..n)           one macOS app window
├─ home screen          the dashboard: what asks for attention, across agents;
│                       the Home desktop takes its place while modules are on
├─ sidebar (1)          its shape follows the profile's flow
│  ├─ attention queue sidebar  attention queue flow: crew, the oldest
│  │                    attention turns, the rest of the agents, automations,
│  │                    desktop chips
│  │  └─ attention queue bar  the attention queue sidebar collapsed into a
│  │                    strip across the top
│  └─ desktop sidebar   desktop flow: each desktop and its tiles
│     └─ collapsed      a thin column of desktop chips
├─ drawer (0..n)        a panel that slides in from the right: attention,
│                       automations or garden; like a side drawer
├─ overview (0..1)      a desktop's row drawn small over the tiles, to find a
│  │                    tile; like macOS Mission Control
│  └─ miniature (0..n)  one tile drawn small; like a thumbnail
├─ popover (0..1)       a floating panel anchored to a part of the window,
│                       such as a button: notifications
├─ menu (0..1)          a short list of choices: snooze options
├─ palette (0..1)       search and run commands, agents and tiles; like the
│                       VS Code command palette (⌘K, ⌘P)
├─ asks view (0..1)     the list of asks and the ask you answer, filling the
│  │                    window below the title bar; like a mail reader
│  └─ panel (0..1)      the column beside the question that shows what the
│                       ask links, and the ask's terminals, one tab each
├─ dialog (0..1)        a modal window that waits for an answer: settings,
│                       confirmations
└─ callout (0..1)       short text from an agent that points at part of the
                        app window; like a guided tour
current desktop         the desktop a profile shows; every window shares it
active tile             the tile a desktop has selected; every window shares it
tile history            the tiles a window has shown; ⌘[ and ⌘] walk it
```

## Profile

Profiles separate everything in attn for the user. For the user and their
agents, things in one profile do not exist in another, and attn does not leak
them across profiles.

## Seed

- planted: open (todo). Plant creates a seed, and replant opens a closed one
  again.
- growing: in progress. A tender claims it. Tend claims it.
- parked: on hold, with no claim. Park puts it down.
- harvested: done. Harvest closes it.
- withered: won't do. Wither closes it.

## Tech debt

### Legacy names

Temporary debt. Read the old name as the new term. Never write the old name.

- pane, leaf → tile
- notebook (as a tile kind) → editor tile
- satellite, satellite shell → terminal tile
- workspace → desktop
- session (of a shell) → terminal
- runtime (runtime_id) → terminal
- thread (Codex) → conversation
- role (as an address), seat → mailbox
- nudge (inbox) → ring
- queue mode, queue flow → attention queue flow
- queue (the user's) → attention queue
- queue sidebar → attention queue sidebar
- queue bar → attention queue bar
- wake (a snooze) → unsnooze
- wake (a crew member) → start
- sleep (a crew member) → close
- asleep → between sessions
- awake → in session
- tender wake → tender resume
- hold (a seed) → claim
- handoff (crew) → letter
- day (crew) → session
- continuity thread → continuity
- dock panel → drawer
- active leaf, active pane → active tile
- leaf history → tile history
- waiting_input → waiting
- pending_approval → needs approval
- reopen → resume
- reporting seed → stake
- artifact (a file on a seed) → seed file
- device (in the relay contract) → phone
- driver (for an adapter) → adapter
- has a link → server lifetime
- address (a <machine>:<path>) → machine path
- attn chat → chat

### Changes to make

- Prompts still say hold and held for a claimed seed
  (internal/prompts/content/crew/garden-*.md,
  internal/prompts/content/crew/v2/garden*.md,
  internal/prompts/content/session/plot-blocked.md,
  internal/prompts/content/skills/attn/references/delegation.md). Say claim and
  tender.
- The Ledger button and action say Reopen. Rename them to Resume.
