-- The data a module screen reads and the functions it calls. A field marked ? may be absent.
-- Session, and the types it uses, follow below from attn's protocol.

-- attn's own data, read via store.of("attn"):
--   sessions      key: session id      Session: every agent of the profile
--   placements    key: session id      Placement: absent for an agent on no desktop
--   desktops      key: desktop id      Desktop
--   machines      key: host id         Machine: "local" for this machine; a session's host names another
--   open_asks     key: session id      Asks: absent while the agent has no open ask
--   asks          key: ask id          Ask: each open ask of the profile
--   queue         key: session or ask id  Queued: each agent, and each open ask with no agent left, that needs the
--                                      person, while queue_v2_enabled and queue_mode_enabled are on
--   queue_tree    key: session or ask id  Branch: since api 5: the same queue as a tree, each agent under the one that
--                                      started it, with the agents above it that are not waiting or are closed;
--                                      in a closed run only the entry that line names has a row
--   seeds         key: seed id         Seed: each seed an agent's seed_id names (the seed the agent was dispatched on,
--                                      not every seed it tends); and the seed that a shown screen's subject names as
--                                      seed, with every seed below it (including closed ones). To list or search all
--                                      seeds of the profile (including all seeds an agent tends via tender = id), call
--                                      store.of("attn").read.seeds(ask). To read one whole seed, call
--                                      store.of("attn").read.seed(id)
--   waits         key: seed id         Wait: each growing seed with an open wait
--   beds          key: bed id          Bed: every bed of the profile
--   settings      key: setting name    string: "true" or "false" for a switch, read with
--                                      store.of("attn").read.value("settings", name)
--   shown         key: session id      Shown: each agent in a tile on screen, and the one the person acts on
--   chains        key: session id      Chain: each agent that delegated or was delegated, whose row shows a chain mark
--   crew          key: member id       Crew: each crew member of the profile
--   bots          key: bot id          Bot: each bot of the profile, while bots_enabled and chat_agents_enabled are on
--   bot_exchanges key: exchange id     BotExchange: an exchange between two bots, shown as one line in both chats; each
--                                      that a shown screen's subject has as exchange, with those of its group
--   bot_maker                          the name card that bot.new opens: open: boolean, busy: boolean, while attn
--                                      makes the bot, and error: string, why the name was refused
--   automations   key: automation id   Automation: each automation of the profile; one whose bot is set is that bot's routine
--   chats         key: session id      Chat: each chat session's current harness, model, effort, composer display label and permission mode
--   harnesses     key: harness id      Harness: each harness a session's agent names
--   runs          key: session id      Run: each agent an automation started, itself or through
--                                      the agents that delegated to it
--   keys          key: action id       string: the keys bound to the action, as attn's menus write them
--   notifications                      unread: number, critical: number, and critical_title: string
--                                      while a critical notification is unread
--   app                                name: string, tagline: string, whats_new_release: string,
--                                      whats_new_banner: string, whats_new_dismissed: boolean,
--                                      home_open: boolean, whether the window shows Home
--   pull_requests key: PR id           PullRequest: each unmuted pull request attn follows
--   pull_requests_meta                 polling_off: string?, rate_limited_until: string?
--   phones        key: device id       Phone: each phone paired with the profile
--   programs      key: module/program  Program: each program of the profile's modules
--   drag                               from: string and to: string, the desktops of a tile dragged now
--   window                             following: boolean, whether this window goes to the next agent that needs the person

export type Placement = {
	desktop: string, -- the id of the desktop the agent is on
	order: number, -- the agent's place among that desktop's agents, from 1
}

export type Desktop = {
	id: string, -- what attn.run("desktop.goTo", { id }) takes
	name: string, -- the title attn's sidebar shows
	home: boolean, -- true for the profile's home desktop
	listed: boolean, -- true for a desktop attn's sidebar lists, as its desktop strip does
	current: boolean, -- true for the desktop the app shows
	empty: boolean, -- true while it holds no tile
	order_key: string, -- sorts desktops in the order attn's sidebar uses
	slot: number, -- the desktop's number key, 0 when it has none
}

export type Queued = {
	session: string?, -- the agent's session; absent for an ask with no agent left, whose id is the key
	title: string?, -- with no session: the ask's subject as plain text
	subtitle: string?, -- with no session: the line under it, such as "no agent · Faster builds"
	place: number, -- its place in the queue, from 1
	since: string?, -- since when it needs the person, such as 2026-12-28T19:09:00Z
}

export type Branch = {
	at: number, -- its row in the tree, from 1
	level: number, -- its level in the tree, from 1
	depth: number, -- indent depth to draw, from 0, capped where names no longer fit; pass as Tree.depth
	waits: boolean, -- true when it waits for the person and appears in queue
	below: { string }, -- keys of the waiting items under it
	name: string?, -- the agent's name, absent for an ask
	role: string?, -- the agent's role, such as "Builder"
	from: string?, -- who started the first agent of a branch, such as "Chief", when that one has a row elsewhere
	said: string?, -- for an agent that does not wait: its state, such as "closed", or "+3" when its row stands for three more
	-- Agents that do not wait and have one agent below them, which does not wait either, form a run with it. A run of
	-- two or more shares one row, its last agent's, until queue.run opens it:
	run: string?, -- the run's first agent, which queue.run takes
	more: number?, -- how many other agents the run has
	open: boolean?, -- whether each of its agents has a row
	line: string?, -- the run's last agent, the only one with a row while the run is closed: its name, role and said stand in the entries of the others too
}

export type Tree = { -- since api 5: where a row sits in a tree and the lines drawn in its indent
	depth: number, -- from 0
	through: { boolean }?, -- for each level above the row's parent, outermost first: whether its line goes on below the row
	more: boolean?, -- whether the row's parent has a later child
	below: boolean?, -- whether a line goes down from the row's own mark, to a row under it or the next of its run
	joined: boolean?, -- whether the row goes on a run: the line comes down from the row above, at the same depth
	level: number?, -- what a screen reader says, from 1; depth + 1 when absent
}

export type Shown = {
	active: boolean, -- true for the agent the person acts on
}

export type Crew = {
	id: string, -- what crew.start takes as member; ui.crewPill draws the member's own icon by it
	name: string, -- "" for a member without one
	chief: boolean, -- true for the profile's Chief
	harness: string?, -- the harness the member is set up with
	launch_desktop: string?, -- the desktop its sessions open on, as attn's menu of the member shows it
	phase: string?, -- the Chief's alone: unconfigured, configuring, starting, in_session, closing or between_sessions
	busy: boolean?, -- the Chief's alone: true while attn sets it up, starts it or closes it
	session: string?, -- the member's session while it is in session
}

export type Bot = {
	id: string,
	profile_id: string,
	name: string,
	description: string?,
	instructions: string,
	instructions_version: number,
	description_version: number,
	skills_version: number, -- goes up with each change of a skill
	memory_version: number, -- since api 2: goes up with each change of a fact that it remembers
	memory: { BotFact }?, -- since api 2: while a shown screen's subject names the bot, and neither what nor routine or what as memory: all that it remembers, by number
	skills: { BotSkill }?, -- while a shown tile's subject names the bot and neither what nor routine: its skills, by title
	skill_changes: { [string]: BotSkillChange }?, -- key: skill/version. The change that a shown screen's subject names with bot, skill and version, while attn keeps it
	versions: { BotVersion }?, -- while a shown screen's subject names the bot: the newest 10 versions of each text, newest first
	folder: string,
	session_id: string,
	last_line: string?, -- the first line of the bot's last reply as plain text
	last_line_at: string?, -- when the bot sent the message that last_line shows, such as 2026-12-28T19:09:00Z; absent without a last_line
	unread: number?, -- how many of the bot's messages, open questions and failed routine runs came since the person last saw its chat or settled its turn; absent when there are none
	index: number, -- sorts bots in the order attn's sidebar uses
	running: number, -- how many workers and routines are running for it now, those that its workers started included
	open_asks: number, -- how many asks of the bot, its routines and its workers wait for the user's answer
}

export type BotVersion = {
	what: string, -- instructions or description
	version: number, -- from 1, counted for each text
	title: string, -- what the change did, such as "Updated instructions"
	text: string, -- the whole text after the change
	restored_from: number?, -- on a revert: the version whose text it brought back, 0 for the empty text before version 1
	saved_at: string,
}

export type BotExchange = {
	id: string, -- same id as its first message
	from: string, -- the id of the bot that wrote first
	from_name: string, -- that bot's name, kept when the bot is removed
	to: string, -- the id of the other bot
	to_name: string, -- that bot's name, kept when the bot is removed
	group: string?, -- when a bot asked several bots in one turn, the id of the first of those exchanges, the same in each of them; otherwise nil
	messages: { BotMessage }, -- oldest first
	ask: string?, -- the id of the open ask that the other bot put to the user for this exchange; nil when there is none
}

export type BotMessage = {
	id: string,
	from: string, -- the id of the bot that wrote it
	text: string,
	answer_wanted: boolean, -- false when the message needs no answer
	sent_at: string,
	error: string?, -- why the other bot could not start for it; nil once that bot has read it
}

export type BotFact = {
	fact: number, -- its number, which commands take
	versions: { BotFactVersion }, -- what it says now, then what it said before each change, newest first
}

export type BotFactVersion = {
	version: number, -- from 1
	text: string,
	quote: BotQuote?, -- the words of the user that it rests on; absent when the user wrote the fact itself
	doubt: BotQuote?, -- later words of the user that may make it wrong
	removed: boolean, -- true when this change removed the fact
	restored_from: number?, -- on a revert: the version that it brought back, 0 for none before version 1
	saved_at: string,
}

export type BotQuote = {
	words: string,
	at: string, -- when the user wrote them in the bot's chat
}

export type BotSkill = {
	skill: string, -- its folder's name, which commands take
	title: string,
	description: string, -- when the bot uses it
	steps: string, -- markdown
	version: number,
	files: { { path: string, full_path: string, size: number, text: string? } }, -- its other files. path is in the skill's folder, full_path on the home's machine; text is absent when the file is not text or is over 256 KB
}

export type BotSkillChange = {
	skill: string,
	version: number, -- the version that the change made
	saved_at: string,
	newest: boolean, -- true while the skill has not changed since
	reverted: boolean, -- true once the next change took this one back
	removed: boolean, -- true while the skill is gone
	files: { { path: string, before: string?, after: string? } }, -- each file that changed, SKILL.md first. before or after is absent when the file was not there, is not text or is over 256 KB
}

export type Automation = {
	id: number, -- as text, its key in automations
	name: string,
	enabled: boolean,
	removed: boolean, -- true also once a one-time schedule's time has passed
	bot: string?, -- the id of the bot whose routine it is
	when: string, -- the trigger in words, such as "Weekdays at 08:30"; on a routine also its named time zone and "Skip missed runs"
	cron: string?, -- on a schedule that repeats
	at: string?, -- on a one-time schedule: the local time in time_zone, or on the home's clock without one, such as 2026-12-20T09:00
	time_zone: string?, -- absent on a routine that follows the home's clock
	next_run_at: string?,
	prompt: string, -- empty on an automation that runs a command
	command: { run: string, directory: string, time_limit: string }?, -- the shell lines it runs in place of an agent
	revision: number, -- counts each change
	session: string?, -- the routine's chat
	runs: { AutomationRun }, -- the newest 10 runs that were not cancelled, newest first. On a routine, entries for skipped runs are included in addition to the 10
	versions: { AutomationVersion }?, -- while a shown screen's subject has the id as automation or routine: the newest 10, newest first
}

-- On a routine, not on other automations, a run is skipped when it is due while the previous run has not ended. Several runs skipped in a row are one entry.
export type AutomationRun = {
	id: string,
	at: string, -- when the run was due, or the newest due time for several runs skipped in a row, with the UTC offset of the home on a routine and of the schedule otherwise
	state: string, -- pending, delivered or failed, and on a routine also skipped
	outcome: string?, -- once a routine's run and any workers it started have ended: answered when it reported, no_reply when it did not, failed, cut_short or interrupted. A skipped entry has no outcome
	line: string?, -- the first line of the run's report, or of what it last wrote when it reported nothing, or the reason it failed. On a skipped entry, a line saying it was skipped, how many times and why
	session: string?, -- the agent that did the run, while attn has it
}

export type AutomationVersion = {
	revision: number,
	name: string,
	when: string,
	prompt: string,
	removed: boolean, -- true on the version that removed it
	saved_at: string,
}

export type Chat = {
	harness: string, -- the chat's current harness id
	model: string?, -- the chat's chosen model id, when known
	effort: string?, -- the chat's chosen effort, when set
	label: string?, -- the model and effort label the chat's composer shows
	permission: { name: string, can_change: boolean }?, -- since api 4: the chat's permission mode as its
	                                                    -- composer names it, and whether its harness has another;
	                                                    -- absent on a phone and until attn reads the chat
}

export type Harness = {
	name: string, -- the name attn shows for the harness
}

export type Run = {
	automation: string, -- the automation's name
	definition: number, -- the automation's id
	superseded: boolean, -- true once a newer run of the automation replaced it
}

export type Program = {
	module: string,
	program: string,
	state: string, -- stopped, changed after a plugin update, crashed when attn stopped restarting it, or started
}

export type Phone = {
	name: string,
	connected: boolean,
}

export type PullRequest = {
	id: string,
	repo: string,
	repo_name: string,
	number: number,
	title: string,
	url: string,
	author: string,
	heading: string, -- "<repo_name> #<number>" for your PRs, "#<number>" for review requests
	host: string?, -- present when more than one GitHub host shares the same repo name
	role: string, -- author, reviewer, or bot-reviewer
	role_said: string,
	role_mark: string,
	updated: boolean, -- true when new commits or comments arrived since your last visit
	approved: boolean,
	settled: boolean, -- true when approved and not updated
	queue_said: string?, -- "Queue" or "Queue #<n>" while in the merge queue
	queue_state: string?, -- MERGEABLE, UNMERGEABLE, LOCKED, AWAITING_CHECKS
	ci: string?, -- success, failure, or pending
	reason: string?, -- present on your PRs when GitHub gives a reason
	index: number, -- order from the daemon
}

export type Machine = {
	reachable: boolean, -- false while attn cannot reach the machine
}

export type Asks = {
	open: number, -- how many of the agent's asks wait for an answer
}

export type Chain = {
	label: string, -- what a screen reader says of the mark
	mark: { icon: string?, letter: string? }, -- the agent's role, one of the two, as ui.agentRow takes it
}

export type Ask = {
	from: string, -- who asks, as attn's Asks panel names them
	subject: string, -- may hold inline markdown
	session: string?, -- the open agent the ask belongs to: its asker, crew member or seed tender; absent while that agent is closed
	to_chief: boolean, -- true when the answer goes to the profile's Chief
	questions: number,
	created_at: string,
	snoozed_until: string?, -- when the agent's snooze ends, which may have passed
}

export type Wait = {
	title: string, -- the seed's title
	step_slug: string, -- the seed's name within its plot
	tender: string, -- who waits
	note: string, -- what it does once it wakes
	next: string, -- the first line of note
	deadline: string, -- when it wakes at the latest
	wakes: string, -- open_session: rings its open session; closed_session: resumes its closed one; member: starts a session for the crew member
	conditions: string?, -- what wakes it sooner, such as "PR #12 · s-1a2b3c closes"
	check: string?, -- ok, or at_risk when attn's last check found a problem with the wake
	check_reason: string?, -- why the wake is at risk
	resume_blocked: string?, -- why its session cannot be resumed; the person resumes it here or hands it over
}

export type Seed = {
	id: string,
	title: string,
	step_slug: string, -- the seed's name within its plot
	status: string, -- planted, growing, harvested, withered or parked
	bed_id: string?, -- the bed the seed is in, its plot's bed for a child; absent when in none
	pulse: string?, -- the one-line status its agent keeps current
	part_of: string?, -- the seed whose plot it is in
	agent: string?, -- the session that works it, or worked it last, which may have closed
	reason: string?, -- why it was harvested or withered
	answers: { SeedAnswer }?, -- the answers to its agent's asks, oldest first
	created_at: string,
	closed_at: string?, -- when it was harvested or withered; nil while it is open
	result: SeedResult?, -- for a closed seed of a plot that the screen's subject names; nil until attn has looked
}

export type SeedResult = {
	reader: string?, -- the agent that started the seed's agent; nil when none did, or when the seed was withered after its agent had closed
	told_at: string?, -- when the reader first wrote in its chat after it read the result; nil until then
}

export type SeedAnswer = {
	question: string,
	answer: string,
	by: string?, -- the bot that answered; absent when the user did
	reason: string?, -- why the bot answered so
	answered_at: string,
}

export type Bed = {
	id: string,
	name: string,
	slug: string,
}

-- What read gives an order function, a row function, and store.read / store.of(owner).read.
-- Each read is recorded: attn runs the function again for an item when something it read changes,
-- and only then. Every value path is scoped to its owner (this module for store.read, or owner
-- for store.of(owner).read).
export type Read = {
	value: (...string) -> any?, -- the value at a path under this owner, such as read.value("settings", "x")
	loaded: (...string) -> boolean, -- whether all there is at a path has arrived. The phone gets a key of split data only once a screen reads it; until then this is false and read.value gives nil. Asking for a key counts as reading it, also before it exists
	passed: (at: string) -> boolean, -- whether an RFC 3339 time has passed; runs again when it does
	since: (at: string) -> number, -- seconds since an RFC 3339 time; a row or a render that reads it runs again each minute
	timeLabel: (at: string) -> string, -- a local time as attn's sidebar writes it: "14:05" today, "tmrw 9:00", otherwise "Mon 9:00"
}

-- What store.of("attn").read gives: Read, and the profile's seeds.
export type AttnRead = Read & {
	-- Lists or searches the profile's seeds, including closed ones. Returns nil only until attn
	-- has looked once. After that, when ask changes, read.seeds returns the previous answer until
	-- the new one arrives. Call only while render runs, not in handlers or in order, row, or head
	-- functions. When the garden changes, attn looks again by itself, but only while the screen is shown.
	seeds: (ask: SeedsAsk) -> SeedsFound?,
	-- Reads one seed of the profile, whole, including closed ones. Returns nil until attn has
	-- looked for id. When only notes changes for the same id, read.seed returns the previous answer
	-- until the new one arrives. notes is a whole number from 0 to 1000: how many of the seed's
	-- newest notes to read, 50 when absent and none for 0. Call only while render runs, as with
	-- read.seeds. While the screen is shown, attn looks again by itself when this seed, a seed in
	-- its answer, or a link to it changes. On the phone, error is always set for now.
	seed: (id: string, ask: { notes: number? }?) -> SeedFound?,
}

-- A seed must match every filter given. An empty string in bed, plot, or tender raises an error.
export type SeedsAsk = {
	search: string?, -- words each seed must match in its title, body, pulse, log, id, or tender's name. Best match first. Blank counts as absent
	closed: boolean?, -- true: only harvested and withered seeds; false: only the others; absent: all
	worker_of: string?, -- bot id or session id: only seeds of agents started by that bot or session, directly or through others, and none below another seed of its agent in part_of
	bed: (string | false)?, -- bed id: only seeds in that bed, by bed_id. false: only seeds in no bed
	plot: (string | false)?, -- seed id: every seed below that plot, at any depth, without the plot itself. false: only seeds in no plot
	tender: (string | false)?, -- session id or crew member id: only seeds tended by that session or crew member now. false: only seeds with no tender. Closed seeds have no tender
	ids: { string }?, -- only seeds with these ids. An id that the profile does not have is left out
	first: number?, -- how many seeds to read, 1 to 200, 50 when absent
	after: string?, -- the id of the last seed that you have; reads those that come after it in the list
}

export type SeedsFound = {
	seeds: { Seed }, -- without search, newest by created_at first. Found seeds omit answers and result
	total: number, -- how many seeds match in all
	error: string?, -- why attn could not look. When set, seeds holds this ask's previous answer, or is empty when there is none
}

export type SeedFound = {
	seed: Seed?, -- without answers and result. Nil only when error is set
	body: string?, -- markdown
	planted_by: string?, -- who planted it, by name, or "you" for the user
	tender: string?, -- who tends it, by name
	authorization: SeedAuthorization?, -- what the user allowed for this seed
	wait: Wait?, -- while its tender waits
	checks: { SeedCheck }, -- the checks it must prove: its own, then, when it has no children, those that plots above it share. A check that this seed itself shares with the seeds below it is left out, and so are removed ones
	notes: { SeedNote }, -- newest first
	notes_total: number, -- how many notes the seed has in all
	children: { Seed }, -- the seeds directly in its plot, including closed ones, without answers and result
	parents: { Seed }, -- the plots above it, outermost first, without answers and result
	related: { SeedRelated }, -- links to other seeds besides plot links, one entry per link
	references: { SeedReference }, -- documents linked to it
	files: { SeedFile }, -- the files in its folder
	error: string?, -- why attn could not read it, such as an unknown id or a seed of another profile. When set, all lists are empty, notes_total is 0, and the other optional fields are nil. An error on a later read replaces the previous answer
}

export type SeedCheck = {
	id: string, -- such as "C3"
	text: string,
	state: string, -- open, reported, confirmed, or rejected
	from_plot: string?, -- the id of the plot that shares this check, or nil for the seed's own
	report: SeedCheckReport?, -- the current report. Nil when state is "open", and may be nil when confirmed or rejected without one
	verdict: SeedCheckVerdict?, -- present only when state is "confirmed" or "rejected". Use state to tell which
}

export type SeedCheckReport = {
	summary: string,
	by: string, -- who reported it, by name, or "you" for the user
	reported_at: string,
	commit: string?, -- the commit the evidence came from, as a full hash
	evidence: { SeedEvidence },
}

export type SeedEvidence = {
	file: string?, -- a seed file's name, or a linked document's path, Notebook id, or web address
	url: string?, -- a web address. Each entry has either file or url
	changed: boolean, -- true when a cited seed file was changed or removed after the report. Always false for linked documents and web addresses
}

export type SeedCheckVerdict = {
	by: string, -- who confirmed or rejected it, by name, or "you" for the user
	decided_at: string,
	reason: string?,
}

export type SeedNote = {
	id: string,
	kind: string, -- note, handoff, answer, edit, move, link, attach, detach, check, or authorization
	by: string, -- who wrote it, by name, or "you" for the user
	body: string, -- markdown
	created_at: string,
}

export type SeedAuthorization = {
	text: string,
	by: string, -- who set it, by name, or "you" for the user
	set_at: string,
}

export type SeedRelated = {
	relation: string, -- blocks, blocked-by, discovered-from (this seed came from work on the other), or discovered (the other came from work on this one)
	seed: Seed, -- without answers and result
}

export type SeedReference = {
	name: string, -- a file's name, a Notebook document's id, or a web address
	path: string?, -- absolute path on the home, for file.open. Nil for a Notebook document, a web address, or a file without an absolute path (such as one in a repository that is only named)
	url: string?, -- a web address, for link.open
}

export type SeedFile = {
	name: string,
	path: string, -- absolute path on the home, for file.open. A screen cannot read the file's contents
	size: number, -- in bytes
}

-- A position is a list compared part by part. Its first part names the item's section.
export type Position = { string | number | boolean | Desc }

-- What store.desc(value) returns: one part of a position that compares in reverse.
export type Desc = { [string]: string | number | boolean }

export type ListSpec = {
	order: (item: any, read: Read, key: string) -> Position?,
	row: ((item: any, read: Read, at: At) -> any)?,
	head: ((section: string) -> any)?,
}

export type StoreOf = {
	list: (...any) -> List, -- (...parts: string, spec: ListSpec) -> List
	read: Read,
}

export type AttnStore = {
	list: (...any) -> List, -- (...parts: string, spec: ListSpec) -> List
	read: AttnRead,
}

export type At = {
	selected: boolean, -- the list's cursor is on this row
	key: string, -- the row's item's key in its keyed list
}

export type List = {
	count: (self: List, section: string) -> number, -- items placed in that section
	len: (self: List) -> number, -- items placed
	sections: (self: List) -> { string }, -- the sections that hold an item, in the list's order
	items: (self: List, section: string?, n: number?) -> { any }, -- placed items in order, read-only: of one section or all, the first n or all
	keys: (self: List, section: string?, n: number?) -> { string }, -- the keys of what items returns, in the same order
}

export type Outcome = {
	outcome: "ok" | "refused" | "unknown",
	result: any?, -- when ok, what a module's own command returns, of the type its [command.<name>] declares
	reason: string?, -- why, when not ok
	run: string?, -- a module's own command: the run id its program got, also when no answer came
}

-- A file or folder value from attn (such as attn.subject(), a command result, or module data).
-- Pass it on as it is. Read path only to show its path.
export type File = { attn: "file", path: string }
export type Folder = { attn: "folder", path: string }

-- Controls a ui.video part by key. Calls apply to what the next render draws under that key, so one press can switch files and play. With no part drawn for that key, the handle reads as loading and calls do nothing.
export type Video = {
	status: (self: Video) -> VideoStatus, -- renders that read status() run again when any field changes
	at: (self: Video) -> number, -- position in seconds, or where the person drags to. Renders that read at() run again each new second, so call it only to show the time
	play: (self: Video) -> (),
	pause: (self: Video) -> (),
	seek: (self: Video, seconds: number) -> (), -- clamped between 0 and length
	step: (self: Video, frames: number) -> (), -- pauses and moves by frames. Negative values step back
	setSpeed: (self: Video, speed: number) -> (), -- 0.25 to 2
}

export type VideoStatus = {
	state: string, -- "loading", "ready", or "failed". Also "failed" where attn plays no video, such as on the phone
	playing: boolean,
	waiting: boolean, -- true while buffering or waiting for a seek
	stepped: boolean, -- true while showing a frame reached by step()
	length: number?, -- duration in seconds, once ready
	speed: number,
}

export type Canvas = {
	clear: (self: Canvas) -> (),
	size: (self: Canvas) -> (number, number),
	pointer: (self: Canvas) -> (number, number, boolean, boolean), -- x, y, inside, down
	count: (self: Canvas) -> number,
	color: (self: Canvas, name: string, alpha: number?) -> number, -- packed RGBA u32 for palette name or "#rrggbb[aa]"
	rect: (self: Canvas, x: number, y: number, w: number, h: number, color: string | number, radius: number?) -> (),
	circle: (self: Canvas, x: number, y: number, r: number, color: string | number) -> (),
	line: (self: Canvas, x1: number, y1: number, x2: number, y2: number, w: number, color: string | number) -> (),
	path: (self: Canvas, points: { number }, w: number, color: string | number, closed: boolean?) -> (),
	fill: (self: Canvas, points: { number }, color: string | number) -> (),
	circles: (self: Canvas, buf: buffer, n: number) -> (), -- n records of x, y, r (f32), color (u32)
	rects: (self: Canvas, buf: buffer, n: number) -> (), -- n records of x, y, w, h, radius (f32), color (u32)
	lines: (self: Canvas, buf: buffer, n: number) -> (), -- n records of x1, y1, x2, y2, w (f32), color (u32)
}

-- local store = require("@attn/store")
declare store: {
	-- A keyed list held in the order its order function gives, over this module's own data.
	-- Pass each path part as its own non-empty text argument, followed by the spec table:
	-- store.list("todo", spec) or store.list("chats", chat_id, "messages", spec).
	-- order returns nil to leave an item out. row builds an item's row for ui.list; a list that
	-- no ui.list draws needs none, and ui.list over a list without row stops with an error. With
	-- head, ui.list draws each section's head before its first item, in the list's one scroll.
	-- Items and what read returns are read-only.
	list: (...any) -> List,
	read: Read,
	-- Writes a value to this module's data at (...parts): store.put("todo", key, value).
	-- Waits for the home. Refused for data that a program draws a surface from.
	put: (...any) -> Outcome,
	-- Removes the value at (...parts) in this module's own data, on put's terms:
	-- store.remove("todo", key).
	remove: (...any) -> Outcome,
	-- Read-only view of another owner's data. store.of("attn") reads attn's data and the garden.
	of: ((owner: "attn") -> AttnStore) & ((owner: string) -> StoreOf),
	-- Marks one part of a position as compared in reverse: { "chats", store.desc(chat.at) }
	-- puts the newest first. Takes text, a number or a boolean.
	desc: (value: string | number | boolean) -> Desc,
}

-- What attn's own parts give up in a crowded title bar, each a number for attn.giveWay.
export type BarSteps = {
	names: number, -- 10: the waiting pill's names go
	critical: number, -- 20: the critical notice goes
	runs: number, -- 30: the runs chip goes and attn's desktops gather into one chip
	profileName: number, -- 40: the profile's name is cut short
	desktops: number, -- 50: the desktop chips go
	shelf: number, -- 60: the shelf goes
	pillWord: number, -- 70: the waiting pill keeps only its number
}

export type Confirm = {
	title: string, -- the question, such as "Delete board?"
	text: string?, -- what happens on yes, under the title
	yes: string?, -- the yes button; "OK" when absent
	no: string?, -- the button that cancels; "Cancel" when absent
	danger: boolean?, -- true draws the yes button in the color of destructive actions
	check: ((values: { [string]: InputValue }, button: string) -> string?)?, -- runs when the person presses a button other than no, before the
	                                                         -- dialog closes, with the values and button of DialogAnswer. Return why
	                                                         -- they do not fit, and the dialog stays open with that reason; return
	                                                         -- nothing, and it closes. It may call attn.run: the other buttons wait
	                                                         -- for it, and no still cancels.
	busy: string?, -- what the yes button says while check runs on yes, such as "Saving…"
}

export type DialogButton = {
	key: string, -- returned as button when it is pressed; each its own, and not "yes"
	label: string,
	look: string?, -- "primary", "quiet" or "danger"
}

export type DialogAsks = Confirm & {
	buttons: { DialogButton }?, -- the buttons besides yes and no
	body: { BodyNode }?, -- what to draw under the text, such as { { id = "branch", k = "field", p = { label = "Branch" } } }
}

-- A node of a surface (attn surface guide), of any kind but button, form and steps, and without actions, keys or drop.
export type BodyNode = { id: string, k: string, p: { [string]: any }?, c: { BodyNode }? }

-- A pressed button, and what the person entered in the body.
export type DialogAnswer = {
	button: string, -- "yes", or the key of one of buttons
	values: { [string]: InputValue }, -- by the id of each field, choice and check in body, whichever button was pressed. A field that does not fit
	                                  -- type, required, min or max refuses only yes, and gives "" for another button
}

-- A field gives its FieldValue, a check true or false, and a choice the picked option, absent until one is picked. With
-- multiple, a choice gives a list of the picked options.
export type InputValue = FieldValue | boolean | { string }

-- A number for a field of type integer or number, bytes for size, text for text, and "" for a field left empty.
export type FieldValue = string | number

export type Prompt = {
	title: string,
	text: string?,
	yes: string?,
	no: string?,
	danger: boolean?,
	check: ((value: FieldValue) -> string?)?, -- as in Confirm, with the value
	busy: string?,
	label: string?, -- these nine are the field's, as in a surface
	placeholder: string?,
	value: string?, -- the text that the field holds at first
	hint: string?,
	lines: number?, -- how many lines tall the field is, 1 when absent. In a taller one Return adds a line, and Cmd or Ctrl with Return answers yes
	type: string?, -- "text" (the default), "integer", "number" or "size" (an amount of memory in MB, GB or TB, such as 60GB)
	required: boolean?, -- true refuses an empty field
	min: FieldValue?, -- the smallest and largest value allowed, for any type but text: a number (bytes for size), or for size also text such as "1GB"
	max: FieldValue?,
}

-- What attn.subject() returns in a screen with place = "dialog", with every default filled in.
export type Dialog = {
	title: string,
	text: string?,
	yes: string, -- already the busy text while yes is checked
	no: string,
	danger: boolean,
	buttons: { DialogButton },
	body: boolean, -- true when there is a body to draw, with ui.surface({ from = "body" })
	starts: string, -- where the keyboard starts: "body", "yes" or "no"
	busy: boolean, -- true while the answer is checked: disable yes and buttons
	held: boolean, -- true while the dialog cannot be cancelled either: disable no
	reason: string?, -- why the last answer was refused, when it belongs under no field
}

-- local attn = require("@attn/attn")
declare attn: {
	-- Runs a command and returns how it ended. `attn module guide luau` says when a screen may run one.
	-- attn's own commands are its actions, by action id. On the agent id names:
	--   agent.open               { id, beside? }  shows the agent; beside: the id of an open agent, for an agent on no desktop to open next to
	--   agent.message            { id, text, picture? }  sends the agent text as the person's own message, which
	--                                              names the module; picture = true adds a picture of the screen,
	--                                              which only a tile or a phone has. `attn module guide luau` says
	--                                              which press sends it
	--   chat.model               { id, harness?, model?, effort?, anchor? }  changes a chat's harness, model or effort; without them, opens attn's model picker
	--   chat.permission          { id, anchor? }  since api 4: opens attn's menu of the chat's permission modes
	--   session.settle           { id }           settles the agent's owed turn
	--   session.snooze           { id, until? }   until: RFC 3339, or 30m, 1h, 2h, 4h, 8h, tomorrow,
	--                                              saturday, monday; without until, opens attn's snooze menu
	--   session.unsnooze         { id }           ends the agent's snooze
	--   session.priority         { id, on? }      without on, flips the agent's priority
	--   session.rename           { id, name? }    without name, opens attn's rename dialog
	--   session.reload           { id }
	--   session.close            { id }
	--   session.cancelCountdown  { id }
	--   session.wait             { id, until }    until as for session.snooze
	--   session.phoneNotifications { id, level, until? }  level: all, attention, none, or default
	--   desktop.moveTo           { id }           asks the person which desktop
	--   desktop.goTo             { id }           shows the desktop with that id in desktops
	--   link.open                { url, where? }  opens an http or https address; where: tile for attn's
	--                                              browser tile, system for the system browser; without
	--                                              where, as a document's link opens for the keys held; the
	--                                              system browser where attn shows no web pages. Also opens
	--                                              attn://seed/<id>, attn://session/<id> and attn://bot/<id>
	--                                              in attn, whatever where says; ok once attn asked, and
	--                                              attn says so when it cannot find the thing
	--   file.open                { file }          opens file (a File from attn or an absolute path on
	--                                              the home) as a document's link does. Returns ok once
	--                                              attn asked, and attn shows why when it cannot open
	--   module.showScreen        { screen, module?, subject? }  shows the screen in a tile opened for
	--                                              subject; module: the screen's own when absent
	--   session.follow           { on? }          sets whether this window goes to the next agent that needs
	--                                              the person; without on, flips it
	--   queue.fold               { on? }          since api 5: sets whether the queue lists only waiting agents,
	--                                              without the agents above them, across windows and paired phones;
	--                                              without on, flips it
	--   queue.run                { id }           since api 5: opens or closes the run id names, a run in queue_tree, in
	--                                              this window until attn restarts
	-- On the ask or the seed id names:
	--   asks.show                { id? }          opens the ask in attn's Asks panel; an open ask from a bot,
	--                                              its workers or its routines opens the bot's chat at its card
	--                                              instead, if the chat has one. Without id, opens the panel
	--   seed.open                { id }           opens the seed in the garden
	-- On the waiting seed id names, a key of waits:
	--   seed.wakeNow             { id }           ends the wait and wakes its agent
	--   seed.cancelWait          { id }           asks the person to confirm ending the wait without waking its agent;
	--                                              ok once attn asked
	--   seed.resumeHere          { id }           resumes the waiting agent's closed session where it ran; ok once attn
	--                                              asked, and attn shows why when that fails; in a screen the
	--                                              person does not see, the outcome says why instead
	--   seed.handOver            { id }           opens attn's delegation of the seed to another agent
	-- On the crew member that member names, a key of crew:
	--   crew.start               { member }       starts the member and shows its agent
	--   crew.close               { member }       asks the member to close
	--   crew.details             { member }       opens the member in attn's crew panel
	-- On pull requests in pull_requests:
	--   pr.refresh               {}                 refreshes pull requests from GitHub
	--   pr.open                  { id }             marks the PR visited and opens its URL
	--   pr.newSession            { id, anchor? }    starts a new worktree session for the PR
	--   pr.chooseHarness         { id, anchor? }    opens the harness picker for a new worktree session
	--   pr.approve               { id }             asks the person to confirm approving the pull request; refuses if cancelled
	--   pr.merge                 { id }             asks the person to confirm merging the pull request
	--   pr.mute                  { id }             mutes the pull request
	--   pr.muteAuthor            { author }         mutes all pull requests by author
	--   pr.muteRepo              { repo }           mutes all pull requests from repo
	-- On bots, while bots_enabled and chat_agents_enabled are on (bot is the bot's id or name):
	--   bot.new                  { name? }        makes a bot and opens its chat; without name, opens the name card of bot_maker,
	--                                              which then shows how a bot.new with a name goes, and closes once the bot is made
	--   bot.cancel               {}               closes the name card
	--   bot.set                  { bot, name?, description?, instructions? }  updates the bot
	--   bot.revert               { bot, what, version? }  brings back the bot's instructions or description from before its newest change; what: instructions or description; version: refused unless it is the newest
	--   bot.remove               { bot }          asks the person to confirm removing the bot, naming what goes and what stays
	--   bot.page                 { bot, tab? }    opens or focuses the bot's page beside its chat
	--                                              (tab: profile, instructions, memory, memory/<fact>, skills, skills/<skill>, routines, routines/<id>, or workers)
	-- On what a bot remembers, since api 2 and while bots are on as above (fact is the fact's number; version: refused unless it is the newest):
	--   memory.set               { bot, text, fact?, version? }  adds a fact, or gives that fact the text
	--   memory.keep              { bot, fact, version? }  says that the fact is still right, which ends its doubt
	--   memory.remove            { bot, fact, version? }
	--   memory.revert            { bot, fact, version? }  takes back its newest change, a removal included
	-- On a bot's skills, while bots are on as above (skill is the skill's folder name; version: refused unless it is the newest):
	--   skill.new                { bot, title, description, steps? }
	--   skill.set                { bot, skill, version?, title?, description?, steps? }  changes what is given
	--   skill.set                { bot, skill, version?, file, text }  gives one of its other files that text
	--   skill.remove             { bot, skill, version?, file? }  removes the skill, or only that file
	--   skill.revert             { bot, skill, version? }  takes back its newest change in all its files, a removal included
	-- On routines, while bots are on as above (routine is the routine's id in automations; revision: refused unless it is the newest):
	--   routine.new              { bot, name, prompt, cron?, at?, time_zone?, catch_up? }  gives the bot a routine; cron or at;
	--                                              time_zone: the home's clock when absent; catch_up, for runs that
	--                                              came due while attn was not running: latest, the default, or skip
	--   routine.set              { routine, revision?, name?, prompt?, cron?, at?, time_zone?, catch_up?, enabled? }  changes what is given;
	--                                              an empty time_zone goes back to the home's clock
	--   routine.remove           { routine, revision? }
	--   routine.run              { routine }      runs it now
	--   routine.revert           { routine, revision? }  takes back its newest change, a removal included
	-- On the open dialog, since api 6 and only from the screen that draws it:
	--   dialog.answer            { button }       answers with that button: "yes", or the key of one of buttons. The dialog
	--                                              closes unless a field or the asker's check refuses the answer
	--   dialog.cancel            {}               closes the dialog with no answer, as Escape does
	-- These run as their keys would: session.new, crew.manage, chief.setup, notifications.toggle,
	-- automations.toggle, session.goToDashboard, session.jumpToWaiting, session.nextRun,
	-- sidebar.agentList, desktop.overview, ui.actionMenu, ui.openSettings, whatsNew.open,
	-- session.toggleSidebar. A screen's exported action(command, args) receives the name and arguments
	-- table of a [command.<name>] that opens it from the palette, and sidebar.agentList calls
	-- action("sidebar.agentList", {}) on the screen that draws the sidebar. whatsNew.dismiss hides the
	-- What's new banner for this release.
	-- A command that changes the home gives its outcome once the home answers.
	-- In a screen the person does not see, a command that opens or moves something in their window is
	-- refused, and so are agent.message, session.follow, pr.newSession and bot.cancel. Every other command makes its
	-- change and leaves the window as it is.
	-- Any other name runs the module's own [command.<name>] with args as given.
	run: (command: string, args: { [string]: any }?) -> Outcome,
	-- Since api 6: asks the person a yes-or-no question in a dialog over the window, and returns true only
	-- when they press the yes button. Escape, a press outside the dialog and the no button return false.
	-- The dialog closes when this screen closes or reloads. Dialogs show one at a time: one asked while
	-- another is open waits for it. Call it where attn.run may run. It raises an error for an option that
	-- does not fit, in a screen that the person does not see, and on a phone.
	confirm: (asks: Confirm) -> boolean,
	-- Since api 6: as confirm, for one value typed in a field. Returns the value, "" when the person leaves the field
	-- empty, and nil where confirm returns false. A value that does not fit type, required, min or max
	-- keeps the dialog open with the reason under the field, and check runs only on one that fits.
	prompt: (asks: Prompt) -> FieldValue?,
	-- Since api 6: as confirm, with more buttons, a body, or both. Returns the answer, and nil where confirm
	-- returns false.
	dialog: (asks: DialogAsks) -> DialogAnswer?,
	now: () -> string, -- the time as RFC 3339, to the second, for a handler to stamp what it writes
	size: () -> { w: number, h: number }, -- the size of the screen's drawing, 0, 0 before its first layout; a render that reads it draws again when it changes
	-- What a title-bar or shelf screen gives up while the title bar's parts would overlap. Call it in render: it
	-- returns the highest step the bar has taken, or 0 while everything fits. Draw less from each of
	-- your steps on. at lists your steps, each a whole number above 0. The bar has one order for attn's
	-- parts and every screen in it: it takes the lowest number first and gives the highest back first,
	-- and it takes steps with one number together. To give way with attn's parts, list a step of
	-- attn.barSteps, and to give way between two of them, a number between theirs.
	-- In a title-bar screen these parts take their steps by themselves, so don't list those:
	-- ui.waitingPill "names" and "pillWord", ui.criticalNotice "critical", ui.runsChip "runs", a
	-- ui.desktopChip with bar = true "desktops", and ui.screen "shelf". To gather your own desktop
	-- chips, list attn.barSteps.runs and from then on draw one ui.desktopChip with more and crowded
	-- in their place.
	-- hides names the parts by key that a step leaves out, when it does nothing else. attn then knows
	-- the room it frees and takes the next step in the same frame. It draws and measures a step without
	-- hides first, so more than two of those can show one crowded frame.
	-- holds is what changes the room your parts need, such as the names or the count they show, or {}.
	-- When it changes, the steps start over from 0. Leave out what your steps change themselves.
	-- In any other screen it returns 0, and attn module show lists a warning.
	giveWay: (asks: { holds: any, at: { number | { at: number, hides: { string }? } } }) -> number,
	barSteps: BarSteps,
	fillWindow: (on: boolean) -> (), -- true fills the window. false restores the screen. Escape also restores it before reaching the script. Works only in a tile or beside an ask
	fillsWindow: () -> boolean, -- true while the screen fills the window. Re-renders on change
	viewOnly: () -> boolean, -- true where the screen may show things but change nothing, such as a bot's details on the phone
	screenIdle: (seconds: number) -> boolean, -- true after that many seconds without a pointer move, drag, or key press in the screen. Read it in render, which re-runs only when the result changes
	scrollIntoView: (key: string) -> (), -- scrolls the part keyed key into view, inside the screen's own drawing; for a ui.virtualList's row, key is what its rowKey returns
	focus: (key: string) -> (), -- hands the keyboard to the ui.field, ui.editor, ui.list, ui.choice, ui.steps or ui.keys keyed key; since api 5, "<list key>/<item key>" puts a ui.list's cursor on that row
	-- Returns what the tile, chat card, or linked-file ask panel was opened for, or nil when
	-- opened for nothing. A screen that draws dialogs gets the Dialog to draw, and draws again when it
	-- changes. Any other subject never changes for that drawing. When module.toml declares
	-- subject (or opens, which implies subject = "file"), attn passes a value of that type
	-- (File or Folder for "file" or "folder"). Pass a File or Folder on as it is to ui.video,
	-- ui.dragFile, attn.run, module.showScreen, or store.put.
	subject: () -> any?,
	drawing: () -> string, -- stable name for this drawing across versions, such as "sidebar"
	text: (key: string) -> string, -- the text of the ui.field or ui.editor keyed key, or ""; a render that reads it draws again as it changes
	-- Replaces the text of the ui.field (all selected) or ui.editor (caret at the start) keyed key, and
	-- returns whether it changed.
	-- If a handler's first wait is attn.run or a data write, setText skips the field when the person
	-- typed since the handler started. Elsewhere, as in a timer, it always replaces the text.
	-- Raises an error while a screen draws. To keep a draft on refusal, omit clears and call
	-- setText(key, "") only when outcome == "ok".
	setText: (key: string, text: string) -> boolean,
	-- Adds text at the end of the ui.field or ui.editor keyed key, the caret after it and nothing
	-- selected, on setText's terms, and returns whether it did.
	appendText: (key: string, text: string) -> boolean,
	canvas: (key: string) -> Canvas, -- the drawing of the screen's ui.canvas part with that key (at most 16 canvases)
	video: (key: string) -> Video, -- controls and reads the ui.video part with that key
	everyFrame: (on: boolean) -> (), -- while on and the screen is shown, calls exported frame(dt); return true only when parts must rebuild. For 10 s after the screen is hidden, each answer to store.put or store.remove still runs its task and one frame
	keyHeld: (name: string) -> boolean, -- true while a key listed in ui.keys is held and the screen has focus (case-insensitive)
}

-- The standard props, such as w, grow, pad, fill and onPress, as the module guide's
-- "Draw with @rune/ui" names them. A part attn draws refuses the ones that set its look.
export type Props = { [string]: any }

-- A child of a container: an element, a string or number drawn as text, or nil to skip.
export type Child = any

-- local ui = require("@rune/ui"). The module guide says what each element draws.
declare ui: {
	-- Containers take (props, children).
	col: (props: Props?, children: { Child }?) -> any, -- stacks its children; scrollY = true scrolls them, and stickBottom = true keeps a scrolled column at its bottom as children arrive, until the person scrolls up
	row: (props: Props?, children: { Child }?) -> any, -- lines its children up
	box: (props: Props?, children: { Child }?) -> any, -- a row whose pinned children sit on top, out of the flow
	spacer: () -> any, -- takes the free room in a row or a column
	text: (content: string | number, props: Props?) -> any, -- one run of text
	words: (content: string | number, props: Props?) -> any, -- { type, color, truncate, wrap }: text in one of attn's type roles (page-title, heading, name, body, small, label, tag, mono, control, compose; "body" when absent); truncate keeps it on one line with an ellipsis; since api 6, wrap = true breaks it into lines
	rich: (
		items: {
			string
			| number
			| {
				text: string | number,
				color: string?,
				bold: boolean?,
				weight: string?,
				italic: boolean?,
				mono: boolean?,
				size: number?,
				underline: (boolean | string)?, -- true or a color
				strike: (boolean | string)?, -- true or a color
				href: string?, -- pressed href is passed to onLink on props
			}
		},
		props: Props?
	) -> any, -- mixed text runs and links
	virtualList: (props: {
		count: number, -- 0..1000000
		renderRow: (i: number) -> any, -- 1-based row index
		estimatedRowHeight: number?, -- 1..100000, default 32
		rowKey: ((i: number) -> string | number)?, -- defaults to row index
		version: any?, -- bump when rows are added, removed, or reordered
		rowVersions: { any }?, -- per-row versions; a row rebuilds only when version or its own entry changes
		onVisibleRows: ((event: { first: number, last: number }) -> ())?, -- 1-based visible row range
		onScroll: ((event: { x: number, y: number, maxX: number, maxY: number, fy: number }) -> ())?,
		gap: number?, -- 0..100000
		scrollY: boolean?, -- false renders inline inside a scrolling column
		key: string?,
		[string]: any, -- standard Props except onPress
	}) -> any, -- builds only the rows in view; pass grow = 1 or it sizes to all rows
	each: (items: { any }, key: string, version: string, build: (item: any) -> any) -> { any }, -- one child per item, rebuilt when its version field changes
	hex: (color: string) -> any, -- a color outside the palette, "#rrggbb"
	live: (...number) -> any, -- a value for offset (x, y) or scale, rotate or opacity (n); v:set(...) moves it at the next paint
	keys: (props: Props, children: { Child }?) -> any, -- { key, keys, onKey = fn({ name, shift }), onText = fn({ text, paste }), onPaste, autofocus }: each entry in keys is "Up", { "Down", "next row" }, or { { "Left", "Right" }, "5 s" }. Key names: Up, Down, Left, Right, Enter, Escape, Home, End, PageUp, PageDown, Backspace, Delete, Space, or one lower-case character
	keyHints: (props: Props) -> any, -- { key, keys }: what the keys of a ui.keys do, from the same list, on one line. A hint that does not fit is left out whole, and an entry without words shows no hint
	spinner: (props: Props) -> any, -- { key }: attn's spinner, as tall as a line of text
	button: (props: Props) -> any, -- { label, look, disabled, onPress, autofocus }, or { icon, key, label, size, disabled, onPress } for an icon button; size = "large" makes the icon larger and gives it the text color, as in attn's video player. Since api 6, autofocus = true gives the button the keyboard when it first shows
	switch: (props: Props) -> any, -- { label, hideLabel, on, onToggle, name, disabled }; with hideLabel, only assistive technology reads the label
	slider: (props: Props) -> any, -- { key, label, value, onChange = fn({ value }), video, look, disabled }: label is read only by assistive technology. value is 0 to 1. Dragging moves the thumb directly, and onChange runs once on release or key press. With video set to a ui.video key instead of value and onChange, the slider follows and seeks that video and runs no script. look = "quiet" draws a thin line without a thumb
	drag: (props: Props, children: { Child }?) -> any, -- { onDrag = fn(e) }: makes its child draggable
	touch: (props: Props, children: { Child }?) -> any, -- { onTouch = fn({ finger, phase, x, y, time, pen }) }: hears each finger and pen on its child by itself, from "down" through "move" to "up" or "cancel". x and y are points from its top left, time is in seconds. pen tells a pen from a finger. The mouse still reaches its child
	canvas: (props: Props) -> any, -- { key, onPointer }: shows the drawing of attn.canvas(key)
	video: (props: { key: string, file: File | string, [string]: any }) -> any, -- plays MP4, MOV, or M4V. Keeps the video's aspect ratio and fills its space. Pass a File from attn as it is, such as file = attn.subject(), or a full path string on the home, such as "/tmp/demo.mp4". Control playback with attn.video(key). attn draws loading and failure states with actions for the person. Playback continues across script restarts and tile moves, and stops when render omits the part. Not allowed in a list. At most 36 per screen
	popover: (props: Props, children: { Child }?) -> any, -- { key, anchor, open, side, align, gap, w, label, title, actions = { { key, label, look, disabled } }, returnFocus, onHover, onAction, onDismiss }: draws its children in attn's own panel beside the part keyed anchor, so its child takes no fill, border or shadow of its own. With title it is attn's small form: the title, the children one under another, and the actions, whose key onAction hears and whose look is "primary", "quiet", "danger" or absent; it sets its own width and takes no w, onHover or label. returnFocus = true gives the keyboard back to the anchor as it closes
	menu: (props: Props) -> any, -- { key, anchor, open, align, width, label, title, items, note, onPick, onDismiss }: attn's row menu, with title over its items. width is minimum width in points (190 by default). Each item is { key, label, detail?, icon?, glyph? } (glyph draws a text mark in place of icon) or { separator = true }
	snoozeMenu: (props: {
		key: string,
		anchor: string, -- the part it opens beside, such as an agent row's event.anchor
		open: boolean?,
		name: string, -- the agent's
		wait: boolean?, -- true: how long to wait for the agent, instead of how long to snooze it
		onPick: (event: { key: string, ["until"]: string }) -> (), -- key: the choice, such as "2h"; until: the time it showed, as session.snooze and session.wait take it
		onWait: (() -> ())?, -- the person asks to wait instead: draw it again with wait = true; needed without wait
		onDismiss: (() -> ())?,
		[string]: any,
	}) -> any, -- attn's menu of snooze times, counted from when it opened
	drop: (props: Props, children: { Child }?) -> any, -- { key, desktop }: a tile dropped here moves to that desktop; works only in a sidebar, title-bar, or shelf screen
	dragFile: (props: Props, children: { Child }?) -> any, -- { key, file, onPress }: the person drags its children into another app as a copy of file (a File from attn or a full path string on the home), when that file is on this computer. A press on a child with an onPress of its own drags nothing, so give the press to dragFile
	ask: (props: Props) -> any, -- { key, ask }: the ask with that id, for the user to answer in place
	logo: (props: {
		harness: string,
		state: string?, -- without it, no ring
		label: string?, -- what a screen reader says
		offline: boolean?, -- the agent's machine is out of reach
		slot: (string | number)?, -- the number of the agent's desktop
		id: string?, -- the session, which picks the mark an agent wears while it launches
		on: string?, -- "panel", "well", "elevated" or "selected": what it lies on
		[string]: any,
	}) -> any, -- a harness's logo in the ring of an agent's state; the state's dot while the person has logos off
	dot: (props: Props) -> any, -- { state, offline }: the dot of an agent's state
	busyDots: (props: Props) -> any, -- { key, size, label }: three dots that hop one after another, the sign that a bot or a worker is busy. size: "small" when absent, before the words that say what is busy, or "large", where a reply will come. They stand still for people who asked for less motion. label is what a screen reader says; without it, a screen reader skips the dots
	askMark: (props: Props) -> any, -- { key, count, bot, onPress }: how many asks an agent has open, nothing at 0. bot: true draws it in the pink of bots, for a question of a bot, its workers or its routines
	refusal: (text: string, props: Props) -> any, -- { key }: why attn refused what a control holds, on the line under it
	errorBox: (text: string, props: Props) -> any, -- { key }: an error as it came, its lines kept, in the box of attn's launch card; a long one scrolls
	editor: (props: Props) -> any, -- { key, label?, placeholder?, language?, onChange = fn({ text }), onSubmit = fn({ text }) }, or { key, readOnly = true, text, language? }: the Notebook's editor over text of any length. Without language, formats markdown as you type; with a language name or file extension (such as "python" or "py"), highlights code (unknown names render plain monospaced text). Drafts persist and read via attn.text/setText like ui.field. Return adds a line, Cmd/Ctrl+Return calls onSubmit, Tab moves focus. Grows with its text, so place it in a ui.col({ scrollY = true }). On a phone, renders as a multi-line ui.field
	field: (props: Props) -> any, -- { key, label, placeholder, lines, look, clears, failed, onChange, onSubmit, onPaste, keys, whenEmpty, onKey, onFocus }: attn's text field, of one line or of lines = n; look = "search" draws the one that filters a list, and failed = true, which that one does not take, marks a field whose text was refused
	surface: (props: { from: string }) -> any, -- the surface this module keeps under its data name from
	card: (props: Props?, children: { Child }?) -> any, -- { onPress }: its children on attn's raised card
	md: (props: { text: string, [string]: any }) -> any, -- markdown: prose, lists, links and code
	badge: (props: { text: string, tone: string?, [string]: any }) -> any, -- a short label in a pill, such as a tag
	date: (props: { value: string, tone: string?, [string]: any }) -> any, -- a day, as YYYY-MM-DD, drawn short, such as Mar 1
	facts: (props: { rows: { { string } }, [string]: any }) -> any, -- label and value pairs, aligned in two columns
	items: (props: { label: string, rows: { { string } }, [string]: any }) -> any, -- since api 6: a bordered list of { title, detail? } rows; label names it for screen readers and is not drawn
	table: (props: { caption: string?, head: { string }, rows: { { string } }, [string]: any }) -> any, -- rows of cells under column headings
	-- A mark that stays as checked says. To let the person change it, store event.checked in onChange and pass
	-- it back as checked.
	check: (props: { key: string, label: string?, checked: boolean?, onChange: ((event: { checked: boolean }) -> ())?, [string]: any }) -> any,
	-- A question whose options the person picks from, with a press, or with a digit key while it has the keyboard.
	-- Unlike ui.check, it keeps the pick itself, in this drawing and across reloads, by key: give a new question a
	-- new key. value is picked until the person picks, and recommended only marks an option. onChange hears
	-- event.value, the picked option, or with multiple = true event.values, all of them. In a ui.form's values the
	-- pick is a string, absent while nothing is picked, or with multiple = true a list, empty while nothing is
	-- picked.
	choice: (props: {
		key: string,
		options: { string },
		label: string?,
		multiple: boolean?,
		value: string?,
		recommended: string?,
		onChange: ((event: { value: string?, values: { string }? }) -> ())?,
		[string]: any,
	}) -> any,
	-- Its children, one under another, over a button that submit labels. onSubmit hears event.values: by key,
	-- the string in each ui.field, the boolean of each ui.check and the pick of each ui.choice inside the form at
	-- any depth, except in a ui.list, ui.virtualList or ui.popover, as they are at the press. A ui.button inside keeps its own onPress, which
	-- hears no values.
	form: (props: {
		key: string,
		submit: string?,
		gap: string?, -- "none", "small", "normal" or "large"
		onSubmit: ((event: { values: { [string]: any } }) -> ())?,
		[string]: any,
	}, children: { Child }?) -> any,
	-- Its children one at a time, with Back, Skip and Keep, then a summary of what the person decided about each,
	-- over a button that submit labels. Each child needs a key of its own; the summary names it by its label prop,
	-- or by its key. While the steps have the keyboard, Enter keeps, s skips, Left and Right go back and on, 1 to 9
	-- pick in the child's first ui.choice, e goes to its first ui.field, and Enter on the summary submits. attn.focus
	-- gives the steps the keyboard. They keep the person's place and verdicts by key, in this drawing and across
	-- reloads, submitted or not: give a new review a new key. onSubmit hears event.items, by child key, and
	-- event.values, what ui.form hears, of every child, skipped ones too. Two inputs with one key share their value,
	-- so key each by its item.
	steps: (props: {
		key: string,
		submit: string?, -- "Send answers" when absent
		onSubmit: ((event: {
			items: { [string]: { verdict: "kept" | "skipped" | "unseen", values: { [string]: any } } },
			values: { [string]: any },
		}) -> ())?,
		[string]: any,
	}, children: { Child }?) -> any,
	icon: (name: string, props: Props?) -> any, -- one of attn's icons, { size = "small", color }. The same names work for icon on [command.<name>] in module.toml, where an unknown name draws the default row icon. Available names: agent, alert-caution, alert-important, alert-note, alert-tip, alert-warning, annotation-cancel, annotation-comment, annotation-delete, annotation-label, arrow-up, artifact, asks, attention, automations, back, bell, board, brain, branch, bring-back, browser, check, chevron-down, chief, clone, collapse, commands, context, copy, crew-sun, delete, desktop-flow, devtools, disclose-closed, disclose-open, done, download, editor, elsewhere, expand, eye, failed, file, flag, focus-agent, focus-document, folder, forward, frame-in, frame-out, full-screen, garden, grip, home, keyboard, leave-full-screen, ledger, machine, machines, main-branch, markdown, moon, needs-you, notebook, opened, overview, pause, pencil, pin, plan, play, plug, plus, pop-out, queue-add, queue-flow, rate-limited, recent, refresh, refresh-failed, repo, repository, review-notes, route, search, settings, skill, slash, star, star-solid, steer, stop, stop-solid, terminal, trash, unfocus, video, working. Delegation roles also have role-search, role-diamond, role-code, role-arrow, role-list, role-bug, role-spark, role-circle, role-layers, and role-chain.
	well: (props: Props, children: { Child }?) -> any, -- { key }: attn's tonal well
	-- The parts of attn's lists. Each needs its key, except gap.
	column: (props: Props, children: { Child }?) -> any, -- { key, scroll }: stacks rows, heads and notes with the insets of attn's lists; scroll = true takes the room left and scrolls
	listRow: (props: {
		key: string,
		title: string | number,
		label: string?, -- what a screen reader says; the title when absent
		strong: boolean?, -- since api 5: the title stands out on a row of one line, as of what waits for the person
		thin: boolean?, -- since api 5: one quiet, lower line led by an open circle, between rows that matter more
		expanded: boolean?, -- since api 5: the row opens and closes what is under it, and is open or not
		quiet: boolean?, -- the title is secondary until the row is current, as for a place
		subtitle: string?, -- a line under the title
		tree: Tree?, -- since api 5: where the row sits in a tree
		detail: string?, -- quiet words after the title, cut before it
		keys: string?, -- a shortcut, shown at the end
		lead: { -- one of these
			icon: string?, -- one of attn's icons
			mark: { icon: string?, letter: string? }?, -- since api 5: a role mark, as in Chain
			dot: string?, -- an agent's state, such as "working", or a palette color
			offline: boolean?, -- with dot: struck through
			size: string?, -- with dot: "small"
			caret: boolean?, -- true: what the row opens is open
			logo: { harness: string, state: string?, label: string?, offline: boolean?, slot: string?, id: string? }?, -- as ui.logo takes them
		}?,
		current: boolean?, -- the window is there
		inView: boolean?, -- the row's thing is on screen
		atCursor: boolean?, -- the keyboard is on it: at.selected in a store.list's row
		dimmed: boolean?, -- its thing is put away
		disabled: boolean?,
		tint: string?, -- "error" or "accent"
		ring: boolean?, -- an accent edge
		settling: { firesAt: string?, held: boolean? }?, -- a line that runs out at firesAt, or stands still while held
		on: string?, -- "well" in a ui.well
		help: string?, -- a tooltip
		description: string?, -- read after the label
		value: (string | number)?, -- read as the row's value
		controls: { { key: string, icon: string, label: string } }?, -- buttons shown while the pointer is on the row
		onControl: ((event: { key: string, anchor: string }) -> ())?, -- key: the control's own; anchor: what a ui.menu opens beside
		onPress: (() -> ())?, -- in a ui.list, leave it out: the list's onOpen hears the press
		[string]: any,
	}, asides: { Child }?) -> any, -- a row of attn's lists; its children stand at its end
	treeLines: (props: Props) -> any, -- since api 5: { depth, through, more, below, joined, h, full, thin }: tree-line indent for a custom row of height h. Place the 16-wide row lead right after it, and set full = true when the lead fills that width (such as an icon), or thin = true when it is a 5-wide open circle
	agentRow: (props: {
		key: string,
		id: string?, -- the session; needed for attn's own agent card
		name: string,
		harness: string,
		state: string,
		says: string?, -- what a screen reader says of its mark, such as "Claude Code · working"
		help: string?, -- a tooltip
		offline: boolean?, -- its machine is out of reach
		slot: (string | number)?, -- the number of its desktop
		priority: boolean?,
		strong: boolean?, -- since api 5: its name stands out whatever its state, as of an agent that waits for the person
		asks: number?, -- how many asks it has open
		trailing: string?, -- how long it has waited, or when it wakes
		subtitle: string?, -- since api 5: a line under the name, such as who started it
		tree: Tree?, -- since api 5: as in ui.listRow
		on: string?, -- "well" for an agent that owes the person a turn, in a ui.well
		inView: boolean?, -- it is on screen
		atCursor: boolean?, -- as in ui.listRow
		ring: boolean?, -- as in ui.listRow
		tint: string?, -- "error" or "accent"
		settling: { firesAt: string?, held: boolean? }?, -- as in ui.listRow
		run: { definition: string, number: number?, label: string? }?, -- definition: its automation's name (a session's automation.definition_name); number: the pull request it is about; label: "Automation: <definition>" when absent
		chain: Chain?, -- its value in chains; without onChain it needs id
		settle: boolean?, -- which buttons it shows on hover; each needs its handler
		snooze: boolean?,
		unsnooze: boolean?,
		onSettle: (() -> ())?,
		onSnooze: ((event: { anchor: string }) -> ())?, -- anchor: what a ui.menu opens beside
		onUnsnooze: (() -> ())?,
		onActions: ((event: { anchor: string }) -> ())?, -- shows the ••• button
		onAsk: (() -> ())?, -- makes the mark of its asks a button
		onChain: ((event: { anchor: string }) -> ())?, -- a press of its chain mark; without it, attn opens its own agent card: hovering the row shows it, a press on the mark pins it. It closes under a menu or a ui.popover with onDismiss, so a row inside such a popover shows none
		onChainHover: ((event: { entered: boolean }) -> ())?, -- the pointer came onto the row, or left it; goes only with onChain
		onPress: (() -> ())?, -- as in ui.listRow
		[string]: any,
	}) -> any, -- an agent's row as attn's sidebar draws it
	head: (props: {
		key: string,
		name: string | number | { { text: string | number, type: string?, color: string? } }, -- words, or spans set as ui.words sets them
		label: string?, -- what a screen reader says; the name when absent
		section: boolean?, -- the name is of a kind of thing, such as Crew, not of one group
		heading: boolean?, -- only names the group, as a head without onPress does
		current: boolean?,
		open: boolean?, -- draws a caret, down when true
		keys: string?,
		disabled: boolean?,
		on: string?, -- "well" in a ui.well
		description: string?,
		action: { key: string, words: string, label: string?, keys: string? }?, -- quiet words at the end that press on their own
		onAction: ((event: { key: string, anchor: string }) -> ())?,
		control: { key: string, icon: string?, glyph: string?, label: string, tone: string?, selected: boolean? }?, -- a small button at the end that always shows: an icon, or a text mark as glyph, in a palette color as tone
		onControl: ((event: { key: string, anchor: string }) -> ())?,
		onPress: (() -> ())?,
		[string]: any,
	}, asides: { Child }?) -> any, -- the heading of a group of rows; its children stand after its name
	foldRow: (props: Props) -> any, -- { key, label, open, onPress }: the quiet line that shows or hides the rest of a list
	note: (text: string, props: Props) -> any, -- { key }: a quiet line in a list that is not a row, such as "Nobody else."
	gap: (between: string) -> any, -- the room between two "section"s of a list, or two "group"s in one
	pill: (props: Props) -> any, -- { key, label, help, look, tone, icon, text, dot, onPress }: a round button, with look = "current", "quiet", "elevated" or "armed", or with tone = a palette color
	pillStrip: (props: Props, children: { Child }) -> any, -- { key, label }: pills side by side, wrapping onto more lines
	crewPill: (props: {
		key: string,
		kind: string, -- "setup" for a Chief who never ran or is starting, "active" for a member with a session, "resting" for one without
		member: string?, -- active and resting: its id in crew, which draws the member's own icon
		name: string,
		chief: boolean?,
		phase: string?, -- setup, which needs it: "unconfigured", "configuring" or "starting", as the Chief's phase in crew says
		busy: boolean?, -- setup: the Chief's busy, which takes no press
		harness: string?, -- setup and active, which needs it
		id: string?, -- active: the session, as are the props down to current
		state: string?,
		offline: boolean?, -- its machine is out of reach
		says: string?, -- as in ui.agentRow
		asks: number?, -- how many asks it has open
		closing: boolean?,
		current: boolean?, -- the person acts on it
		help: string?, -- active: a tooltip
		onPress: (() -> ())?, -- setup and active
		onAsk: (() -> ())?, -- active: makes the mark of its asks a button
		onActions: ((event: { anchor: string }) -> ())?, -- active and resting: shows the ••• button
		onStart: (() -> ())?, -- resting, which needs it: the person confirmed the start
		[string]: any,
	}) -> any, -- a crew member as attn's sidebar draws it. A first press on a resting member asks for a second, which runs onStart; the Chief starts at one press
	monogram: (props: {
		name: string,
		size: string?, -- small, regular (when absent) or large
		busy: boolean?, -- draws the three hopping dots over its lower right corner
		glow: boolean?, -- a soft light in the picture's color breathes around it: something is running for the bot. It stands still for people who asked for less motion
		on: string?, -- "panel", "well", "elevated" or "selected": what it lies on, so that the gap around the dots has the same color
		[string]: any,
	}) -> any, -- a bot's picture, the first letter of its name in the color attn gives that name
	botRow: (props: {
		key: string,
		name: string,
		subtitle: string?, -- the line under its name: its last_line, or its description
		lastLineAt: string?, -- its last_line_at, when subtitle is its last_line: the time at the right of its name
		state: string?, -- its session's state, "idle" when absent: "working" draws three hopping dots on its picture, and "waiting_input" draws the same "?" as asks does
		running: number?, -- its running: above 0, its picture glows
		asks: number?, -- its open_asks: above 0, the row shows a "?" at the right edge in place of the unread number
		unread: number?, -- its unread: a number at the right edge; none when absent or 0
		inView: boolean?, -- its chat is the one the person acts on
		atCursor: boolean?, -- as in ui.listRow
		[string]: any,
	}) -> any, -- a bot as attn's sidebar draws it, in the row of a ui.list whose onOpen opens the bot
	nameCard: (props: {
		key: string, -- its field is keyed key .. ".name"
		label: string?, -- what a screen reader calls the field; the placeholder when absent
		placeholder: string?,
		action: string, -- the button that makes it, such as "Make"
		error: string?, -- why the name last submitted was refused, shown until the person changes the name; clear it in onSubmit
		busy: boolean?, -- it is being made: the buttons and Return do nothing
		returnFocus: string?, -- the part that gets the keyboard when the card goes with the keyboard in it
		onSubmit: (event: { text: string }) -> (),
		onCancel: () -> (), -- Cancel or Escape
		[string]: any,
	}) -> any, -- a card in a list that asks for a name and makes something by it. Each time it shows, its field is empty and takes the keyboard
	desktopChip: (props: {
		key: string,
		id: string?, -- in a sidebar, title-bar or shelf screen, the desktop a tile dropped on the chip moves to
		name: string?, -- needed, as slot is, without more
		slot: number?, -- the number it shows
		current: boolean?,
		home: boolean?, -- the window shows Home, so no desktop is in view
		empty: boolean?,
		waiting: number?, -- how many agents wait for the person there
		asks: number?, -- how many asks are open there
		keys: string?, -- the shortcut that goes there
		drop: string?, -- while a tile is dragged: "source" for the desktop it left, "target" for the one it is over, "accepts" for any other
		more: number?, -- draws +more instead, for desktops without a chip of their own; takes current, waiting and crowded
		crowded: boolean?, -- with more: they are left out for want of room, not of a shortcut
		bar: boolean?, -- the title bar's chip: 26 tall in place of 20, with how many wait as a number over its corner, which reaches 6 past the chip
		onPress: (() -> ())?,
		[string]: any,
	}) -> any, -- a desktop as its number in attn's strip
	-- The hover of the next two opens attn's own list below them, in a title-bar or shelf screen only. Their press, and criticalNotice's, does what attn's does in any screen.
	waitingPill: (props: {
		key: string,
		waiting: number?, -- how many agents wait for the person
		unreachable: number?, -- how many more wait on machines attn can't reach
		names: { string }?, -- the first of them, in order; shown while there is room
		more: number?, -- how many wait past those named
		words: boolean?, -- false: the count as waiting's number alone, and no caret; names still show
		onPress: (() -> ())?, -- in place of attn's agent search
		onHover: ((event: { entered: boolean }) -> ())?, -- in place of attn's list of agents
		[string]: any,
	}) -> any, -- the title bar's pill of the agents that wait
	runsChip: (props: {
		key: string,
		automations: number?, -- how many automations the runs are of
		runs: number?, -- the runs on desktops, without those a newer run replaced
		needing: number?, -- the runs that need the person, replaced ones too
		keys: string?, -- the shortcut that opens the oldest waiting
		onPress: (() -> ())?, -- in place of opening the oldest run waiting
		onHover: ((event: { entered: boolean }) -> ())?, -- in place of attn's list of the runs
		[string]: any,
	}) -> any, -- the title bar's count of automation runs; nothing while runs and needing are 0
	criticalNotice: (props: {
		key: string,
		count: number?, -- how many critical notifications are unread
		title: string?, -- the newest's title; "Critical notification" when absent
		onPress: (() -> ())?, -- in place of opening attn's notifications
		onHover: ((event: { entered: boolean }) -> ())?,
		[string]: any,
	}) -> any, -- the title bar's notice, 96 to 260 wide; nothing while count is 0
	chipStrip: (props: {
		key: string,
		name: string, -- the words under the chips, such as the current desktop's name
		label: string?, -- what a screen reader calls the chips; the name when absent
		action: { key: string, words: string, label: string?, keys: string? }?, -- as in ui.head
		onAction: ((event: { key: string, anchor: string }) -> ())?,
		[string]: any,
	}, children: { Child }?) -> any, -- the strip of chips at the foot of attn's sidebar
	-- The title bar's shelf, 40 high and as wide as its row has room for. attn's own shelf names the
	-- desktop's columns. A screen with place = "shelf" stands there instead, in attn's own title bar
	-- too, while the person has it picked in the command palette. That screen keeps its own keys,
	-- data and commands. Only a title-bar screen with at = "middle" can draw the shelf, once. Put it straight in the row that
	-- render returns: attn measures that row, and there the shelf narrows as far as it can before the
	-- bar takes a step. It takes no room and leaves no gap once the shelf has gone, or while its
	-- screen returns nil.
	screen: (props: { key: string, place: "shelf" }) -> any,
	steady: (props: Props, children: { Child }) -> any, -- shows its first child in the room of the tallest of them, so what stands below stays put as the shown one changes; the others are never seen, and each child takes keys of its own
	image: (props: Props) -> any, -- { key, src, w, h, fit, radius, alt, help, onPress }: picture from ATTN_MODULE_FILES at the home or the module folder (PNG, JPEG, GIF, WebP, AVIF, BMP, ICO, SVG; animations show frame 1). w and h are required in points; alt shows when missing or unsupported
	media: (props: {
		key: string?,
		src: string,
		alt: string?, -- shown when attn cannot show the picture; src when absent
		caption: string?,
	}) -> any,
	list: (props: {
		from: List,
		key: string?, -- keep it across versions, so the list keeps its scroll
		sections: { string }?, -- only the items of these sections, in this order; every item when absent
		folded: { string }?, -- sections whose head shows without their items
		scrollY: boolean?, -- false: scroll with the part around it that has scrollY = true
		rowHeight: number?, -- 28 when absent
		onOpen: ((event: { key: string }) -> ())?, -- the person pressed a row or pressed Return on it
	}) -> any,
}

-- task, a global in every screen. A function it runs changes what the screen shows once attn
-- draws again, and attn draws nothing while a task waits.
declare task: {
	delay: (seconds: number, fn: (...any) -> (), ...any) -> thread, -- runs fn once, seconds from now
	spawn: (fn: (...any) -> (), ...any) -> thread, -- runs fn now, until it waits
	defer: (fn: (...any) -> (), ...any) -> thread, -- runs fn once the current handler ends
	wait: (seconds: number?) -> number, -- in a task, waits that long, or a frame, and returns the seconds it waited
	cancel: (task: thread) -> (), -- stops a task that waits
}
