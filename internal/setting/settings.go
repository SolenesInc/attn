package setting

var (
	AsksEnabled = feature("asks_enabled", "Enable agent asks: true or false. On by default; applies to new agents.", Info{
		Name:    "Asks",
		Summary: "Answer agents' questions from one drawer.",
		Group:   Agents,
		Applies: NewAgents,
		Stage:   OnByDefault,
		Where:   "Agents and models → Session defaults",
		Since:   "2026-10-18",
		Search:  "questions answer decisions drawer",
	})
	AttnStackEnabled = feature("attn_stack_enabled", "Install the Attn Stack, the a-* skills you type by name, such as /a-discuss: true or false. Needs the attn-workflow skill. Off by default.", Info{
		Name:    "Attn Stack",
		Summary: "Skills you type by name, such as /a-discuss in Claude Code or $a-discuss in Codex.",
		Note:    "Turning it off removes them.",
		Group:   Agents,
		Applies: Now,
		Stage:   OffByDefault,
		Where:   "Skills",
		Since:   "2026-12-04",
		Search:  "a- skills slash discuss align plan prototype debug correct reframe sharpen reflect catchup ketchup video attn-workflow",
	})
	GardenV2Enabled = feature("garden_v2_enabled", "Enable Garden v2: curated project beds with repository auto-routing, one-line seed pulses, calm Beds/lenses Garden views, and growing-seed close guards: true or false. Experimental; off by default.", Info{
		Name:    "Garden v2",
		Summary: "Organize seeds into curated beds with repository auto-routing, Now/Triage/All lenses, one-line seed pulses, and growing-seed close guards.",
		Group:   Interface,
		Applies: Now,
		Stage:   Experimental,
		Since:   "2026-11-24",
		Search:  "garden v2 beds lens now triage pulse close guard growing seed park wait",
	})
	PhoneAccessEnabled = feature("phone_access_enabled", "Let paired phones reach this home's sessions: true or false. Off by default.", Info{
		Name:    "Phone access",
		Summary: "Let phones you pair see this home's agents.",
		Note:    "Turning it off disconnects every phone.",
		Group:   Connections,
		Applies: Now,
		Stage:   Experimental,
		Since:   "2026-11-02",
		Search:  "mobile iphone pair",
	})
	ExternalMCPEnabled = feature("external_mcp_enabled", "Serve attn's external MCP endpoint on loopback for paired MCP clients: true or false. Experimental; off by default.", Info{
		Name:    "External MCP",
		Summary: "Let paired MCP clients drive one profile over loopback /v1/mcp.",
		Note:    "Turning it off refuses external MCP requests immediately.",
		Group:   Connections,
		Applies: Now,
		Stage:   Experimental,
		Since:   "2026-12-21",
		Search:  "mcp client external token pair",
	})
	AnalyticsEnabled = feature("analytics.enabled", "Record usage analytics on this home and its outposts: true or false. Off by default.", Info{
		Name:    "Usage analytics",
		Summary: "Keep a redacted record of how attn is used, here and on outposts.",
		Note:    "Nothing is sent unless you turn on sharing.",
		Group:   Data,
		Applies: Now,
		Stage:   OffByDefault,
		Where:   "Analytics",
		Since:   "2026-10-24",
		Search:  "telemetry vents record",
	})
	ChatAgentsEnabled = feature("chat_agents_enabled", "Run harnesses in attn chats: true or false. Experimental and in progress; off by default.", Info{
		Name:    "Chat agents",
		Summary: "Run harnesses in attn chats. In progress: it runs the Claude Code installed on each machine in a chat through attn's port of the Claude Agent SDK, and Codex, agy, OpenCode and Pi over ACP, with each chat's model and effort picked in the chat, reads a chat's transcript, usage and edited files as it does for any session, and paces how fast a chat's changes reach a screen that falls behind.",
		Group:   Agents,
		Applies: Now,
		Stage:   Experimental,
		Since:   "2026-12-08",
		Search:  "chat acp sdk harness agent courier",
	})
	AttnxChatEnabled = feature("attnx_chat_enabled", "Run attnx, attn's own coding agent, in attn chats: true or false. Needs chat_agents_enabled, attnx on the machine, which attn downloads in Settings → Chat and then keeps at the newest release, and a sign-in with ChatGPT there, or a key in attnx.openai_key, attnx.anthropic_key or attnx.opencode_key. Experimental and in progress; off by default.", Info{
		Name:    "attnx chats",
		Summary: "Run attnx, attn's own coding agent, in attn chats on your ChatGPT plan, or on your own OpenAI, Anthropic or OpenCode API key. attnx keeps each step of a chat on disk, so a chat goes on after a crash without doing a step twice. Needs Chat agents, attnx, which attn downloads in Settings → Chat and then keeps at the newest release, and a sign-in with ChatGPT there, or a key in attnx.openai_key, attnx.anthropic_key or attnx.opencode_key.",
		Group:   Agents,
		Applies: Now,
		Stage:   Experimental,
		Since:   "2026-12-22",
		Search:  "attnx coding agent openai chatgpt anthropic claude opencode sign in api key own chat harness",
	})
	CodexChatBackgroundCompactionEnabled = feature("codex_chat_background_compaction_enabled", "Let Codex compact a chat in the background once it reaches 85% of its context window: true or false. Needs chat_agents_enabled. Experimental and in progress; off by default.", Info{
		Name:    "Codex background compaction",
		Summary: "Let Codex compact a chat in the background once it reaches 85% of its context window. Needs Chat agents.",
		Group:   Agents,
		Applies: NewAgents,
		Stage:   Experimental,
		Since:   "2026-12-21",
		Search:  "codex chat background async compaction threshold",
	})
	ChatIdleCompactionEnabled = feature("chat_idle_compaction_enabled", "Compact idle Claude Code chats of 200,000 tokens or more as chat_idle_compaction says: true or false. Needs chat_agents_enabled. Experimental and in progress; off by default.", Info{
		Name:    "Idle chat compaction",
		Summary: "Compact idle Claude Code chats of 200k tokens or more before their prompt cache expires, or before your next message once it has. Needs Chat agents.",
		Group:   Agents,
		Applies: Now,
		Stage:   Experimental,
		Since:   "2026-12-21",
		Search:  "chat idle compaction cache expire claude",
	})
	ChatGoBackEnabled = feature("chat_go_back_enabled", "Go back to an earlier message of a chat and go on from there: true or false. Needs chat_agents_enabled. Experimental and in progress; off by default.", Info{
		Name:    "Go back in a chat",
		Summary: "Go back to a message you sent earlier in a chat, change it, and go on from there. The agent forgets what came after it. Needs Chat agents.",
		Group:   Agents,
		Applies: Now,
		Stage:   Experimental,
		Since:   "2026-12-26",
		Search:  "chat go back rewind undo edit message earlier bring back",
	})
	OpenCodeTerminalEnabled = feature("opencode_terminal_enabled", "Offer OpenCode for new terminal sessions, each profile on a private OpenCode server: true or false. On by default; turning it off keeps the OpenCode terminals already running.", Info{
		Name:    "OpenCode terminals",
		Summary: "Offer OpenCode for new terminal sessions. Each profile gets its own private OpenCode server with its own conversations, and each terminal attaches OpenCode's own interface to it.",
		Note:    "Turning it off starts no new OpenCode conversation and keeps the ones already running.",
		Group:   Agents,
		Applies: Now,
		Stage:   OnByDefault,
		Where:   "Agents and models → Session defaults",
		Since:   "2026-12-15",
		Search:  "opencode terminal harness agent server",
	})
	AttentionSupervisor = feature("attention_supervisor", "Let the attention supervisor look after agents that stopped quietly or wait on a background task: it opens the turn of one that still needs the user, and first asks the agent, or a delegate's dispatcher, in their inbox when they can settle it. When its rules cannot decide, it asks the models in brout.config's routing list, or a small model on your harness account while that list is empty. Off, only its rules decide and no model is asked: true or false. Experimental; off by default.", Info{
		Name:    "Attention supervisor",
		Summary: "Open the turn of an agent that stopped quietly but holds a result or waits on something that will never come, after asking the agent or its dispatcher first. When its rules cannot decide, it asks the decision models brout routes to, and otherwise a small model on your harness account.",
		Group:   Agents,
		Applies: Now,
		Stage:   Experimental,
		Since:   "2026-11-28",
		Search:  "attention supervisor verdict queue quiet stop open turn judge brout decision model routing provider",
	})
	MachinesEnabled = feature("machines_enabled", "Let each machine of this home report its capacity, its vitals, one health word and its processes when asked, keep the last hour of its load in memory, and add attn machine: true or false. Experimental; off by default.", Info{
		Name:    "Machine health",
		Summary: "Show each machine's capacity, vitals and health with attn machine ls, and its processes with attn machine ps.",
		Group:   Connections,
		Applies: Now,
		Stage:   Experimental,
		Since:   "2026-12-05",
		Search:  "machines health vitals cpu memory disk pressure outposts load processes",
	})
	RepositoryResolverEnabled = feature("repository_resolver_enabled", "Let attn delegate --repo find a repository on the target machine, or clone it into that machine's projects folder, and show each machine's projects folder in Settings → Machines: true or false. Experimental; off by default.", Info{
		Name:    "Repositories on every machine",
		Summary: "Delegate with attn delegate --repo, which finds the repository on the machine or clones it into the machine's projects folder. Show and change each machine's projects folder in Settings → Machines.",
		Group:   Connections,
		Applies: Now,
		Stage:   Experimental,
		Since:   "2026-12-05",
		Search:  "repository resolver projects folder directory machines outposts clone",
	})
	DelegationRoutingEnabled = feature("delegation_routing_enabled", "Let a delegation's machine follow a routing chosen for the call, its chain or the home: here, auto, a machine or a group of machines; attn picks the least busy machine of a pool and clones the repository there when it lacks it: true or false. Needs repository_resolver_enabled. Experimental; off by default.", Info{
		Name:    "Delegation routing",
		Summary: "Send delegations to another machine, a group of machines or the least busy machine, for one call, one chain of agents or the whole home. Needs Repositories on every machine.",
		Group:   Connections,
		Applies: Now,
		Stage:   Experimental,
		Since:   "2026-12-06",
		Search:  "delegation routing machines outposts groups auto balance pool here",
	})
	IdleWorktreeCleanupEnabled = feature("idle_worktree_cleanup_enabled", "Let the hourly worktree sweep on the home remove any tracked worktree idle for worktree_cleanup_idle_days, or idle a few days while its disk runs low, saving it to local Git first so attn puts it back when you return; off, the sweep removes only merged, pushed and clean worktrees: true or false. Experimental; off by default.", Info{
		Name:    "Idle worktree cleanup",
		Summary: "Let the hourly sweep remove idle worktrees whether or not their branch is merged, after saving each one to local Git. Resuming a session or seed puts the worktree back. attn worktree preview shows what the sweep would do.",
		Group:   Data,
		Applies: Now,
		Stage:   Experimental,
		Since:   "2026-12-16",
		Search:  "worktree sweep cleanup idle disk space remove restore saved checkout",
	})
	AttnDocsEnabled = feature("attn_docs_enabled", "Enable attn docs, the structured block-tree document format (.attndoc) and editor for Seeds, Launcher notes, and converted Notebook docs: true or false. Experimental; off by default.", Info{
		Name:    "attn docs",
		Summary: "Edit Seeds, Launcher notes, and converted Notebook docs as structured block documents (.attndoc) with resizable tables, columns, callouts, and native phone rendering.",
		Note:    "Existing .attndoc files stay openable when this is turned off.",
		Group:   Interface,
		Applies: Now,
		Stage:   Experimental,
		Since:   "2026-12-18",
		Search:  "attn docs attndoc block editor seeds launcher notes tables columns callouts",
	})
	ModulesEnabled = feature("modules_enabled", "Let a profile's modules run: folders declared by module.toml that add screens, data, commands and programs, made and changed with attn module: true or false. With surfaces_enabled on too, Home is a desktop whose tiles modules draw. Experimental and in progress; off by default.", Info{
		Name:    "Modules",
		Summary: "Make and change modules, folders in your profile that add screens, data, commands and programs to attn, with attn module. In progress: attn checks, runs, undoes and sends a module's source to the app, and the desktop app draws a module's sidebar and tile screens, such as the built-in Sessions. With Surfaces on too, Home is a desktop of tiles that modules draw.",
		Group:   Interface,
		Applies: Now,
		Stage:   Experimental,
		Since:   "2026-12-19",
		Search:  "modules module.toml screens sessions sidebar pull push undo restore luau",
	})
	SurfacesEnabled = feature("surfaces_enabled", "Let agents, scripts and modules' programs draw surfaces, trees of attn's own parts described as data, with attn surface or as a module's screen, and make Home a desktop at the top of the desktops: true or false. A module's surfaces and the Home desktop also need modules_enabled. Experimental and in progress; off by default.", Info{
		Name:    "Surfaces",
		Summary: "Let agents and scripts show surfaces, such as forms, tables, steps and boards, drawn from attn's own parts in a tile. With Modules on, Home is a desktop of tiles that modules draw, and modules draw surfaces too, as the Kanban module draws its board. In progress: the desktop app draws surfaces, and the phone draws those that an ask or a chat links.",
		Group:   Interface,
		Applies: Now,
		Stage:   Experimental,
		Since:   "2026-12-20",
		Search:  "surfaces tiles home dashboard sessions pull requests asp kanban board program screen cards drag drop",
	})
	VideoPlayerEnabled = feature("video_player_enabled", "Play MP4, MOV and M4V recordings in attn on the Mac, beside an ask, in a tile and across the window, when you open one from a link: true or false. While it is off, and on Linux, a recording opens in the system's player, as WebM always does. Experimental; off by default.", Info{
		Name:    "Video player",
		Summary: "Play MP4, MOV and M4V recordings inside attn on the Mac, beside an ask or in a tile, when you open one from a link. While it is off, and on Linux, they open in your system's player, as WebM always does.",
		Group:   Interface,
		Applies: Now,
		Stage:   Experimental,
		Since:   "2026-12-24",
		Search:  "video player recording mp4 mov m4v webm play movie",
	})
	BotsEnabled = feature("bots_enabled", "Let you make bots: permanent agents you message at any time, each with its own chat, instructions and folder, made and changed with attn bot. Needs chat_agents_enabled and modules_enabled: true or false. Experimental and in progress; off by default.", Info{
		Name:    "Bots",
		Summary: "Make bots, permanent agents you message at any time, each with one chat, its instructions and a folder in the Notebook, from the sidebar or with attn bot. In progress: the desktop app shows bots in the sidebar with their chat and page. Needs Chat agents and Modules.",
		Group:   Interface,
		Applies: Now,
		Stage:   Experimental,
		Since:   "2026-12-20",
		Search:  "bots bot assistant permanent agent chat instructions",
	})
	TileCallsEnabled = feature("tile_calls_enabled", "Let agents, people and modules call the tiles on a desktop, and let tiles say which files they open: a file opens in the module screen that declares its type, or in the opener chosen in file_openers, from attn open, a link, a module and a file dropped on that screen. A module command with a title is in the palette and can have a shortcut, and a screen can let the person drag files out: true or false. Module screens also need modules_enabled. Experimental and in progress; off by default.", Info{
		Name:    "Tile calls and file openers",
		Summary: "Let agents, people and modules call tiles, and let tiles open files by their type. In progress: agents call tiles with attn tile, a module's screen can open the file types it declares, Settings → Files and locations picks the opener for each type, a module's titled commands are in the palette and take shortcuts, and files drag into and out of a screen. Needs Modules for module screens.",
		Group:   Interface,
		Applies: Now,
		Stage:   Experimental,
		Since:   "2026-12-22",
		Search:  "tiles tile calls methods file openers file types open with csv modules",
	})
	ArtifactsEnabled = feature("artifacts_enabled", "Let agents publish artifacts, self-contained web pages the user opens from an ask on any machine and on the phone, with attn artifact publish: true or false. On by default.", Info{
		Name:    "Artifacts",
		Summary: "Let agents publish web pages that asks link to, kept at the home with every version, and opened on any machine and on the phone.",
		Group:   Interface,
		Applies: Now,
		Stage:   OnByDefault,
		Where:   "Agents and models → Session defaults",
		Since:   "2026-12-08",
		Search:  "artifacts pages html publish web prototype mockup",
	})
	DesktopAudioEnabled = feature("desktop_audio_enabled", "Play focus-gated desktop audio cues when an agent needs approval, hits an error, opens an ask, owes a turn, or finishes a delegation: true or false. Experimental; off by default.", Info{
		Name:    "Desktop audio",
		Summary: "Play focus-gated sound cues for approvals, errors, asks, owed turns and finished delegations. Configure channels, pack and volume in Settings → Attention queue.",
		Group:   Interface,
		Applies: Now,
		Stage:   Experimental,
		Since:   "2026-12-06",
		Search:  "sound sounds audio chime cue alert focus blurred volume pack subtle crisp system",
	})
	BrowserChromiumEnabled = feature("browser_chromium_enabled", "Run browser tiles on the Chromium engine attn carries: true or false. Experimental; off by default.", Info{
		Name:    "Chromium browser tiles",
		Summary: "Run browser tiles on Chromium instead of WebKit. Browser tiles move to it when attn next starts.",
		Group:   Interface,
		Applies: Now,
		Stage:   Experimental,
		Since:   "2026-12-17",
		Search:  "chromium chrome cef browser engine webkit extensions 1password",
	})
)

const (
	ChatIdleCompactionBeforeCacheExpires = "before_cache_expires"
	ChatIdleCompactionOnReturn           = "on_return"
	ChatIdleCompactionNever              = "never"
)

const (
	LauncherListsClisFirst  = "clis_first"
	LauncherListsChatsFirst = "chats_first"
	LauncherListsClis       = "clis"
	LauncherListsChats      = "chats"
)

const (
	BotChatShowsLast = "last"
	BotChatShowsSent = "sent"
	BotChatShowsAll  = "all"
)

var (
	NotebookSyncState            = add(&Setting{Key: "notebook_sync_state", Class: Machine, Kind: Computed, Description: "Current Notebook sync state on this machine."})
	NotebookSyncLastError        = add(&Setting{Key: "notebook_sync_last_error", Class: Machine, Kind: Computed, Description: "Current Notebook sync error and its reason."})
	OutpostState                 = add(&Setting{Key: "outpost_state", Class: Machine, Kind: Computed, Description: "Whether this machine's home bridge is connected: bridged or off. A machine that dials its home also shows dialing or refused."})
	OutpostHome                  = add(&Setting{Key: "outpost_home", Class: Machine, Kind: Computed, Description: "Recorded home id. Release it with attn enrollment leave."})
	UpdateInstallKind            = add(&Setting{Key: "update_install_kind", Class: Machine, Kind: Computed, Description: "How attn was installed on this machine."})
	UpdateCurrentVersion         = add(&Setting{Key: "update_current_version", Class: Machine, Kind: Computed, Description: "The version of the running build."})
	UpdateCurrentCommit          = add(&Setting{Key: "update_current_commit", Class: Machine, Kind: Computed, Description: "The commit of the running build."})
	UpdateAvailableVersion       = add(&Setting{Key: "update_available_version", Class: Machine, Kind: Computed, Description: "The newer published release, if any."})
	UpdateAvailableURL           = add(&Setting{Key: "update_available_url", Class: Machine, Kind: Computed, Description: "The web page of the newer published release, if any."})
	UpdateCheckedAt              = add(&Setting{Key: "update_checked_at", Class: Machine, Kind: Computed, Description: "When attn last looked for a published release."})
	UpdateCheckError             = add(&Setting{Key: "update_check_error", Class: Machine, Kind: Computed, Description: "Why the last look for a published release failed."})
	OutpostLastError             = add(&Setting{Key: "outpost_last_error", Class: Machine, Kind: Computed, Description: "Last outpost bridge error, kept until the next successful connection."})
	CaptureShortcut              = add(&Setting{Key: "capture.shortcut", Class: Machine, Kind: Free, Description: "Global shortcut for Quick Capture. Empty turns the shortcut off."})
	QueueShowHiddenSessions      = add(&Setting{Key: "queue_show_hidden_sessions", Class: Home, Kind: Bool, Default: On, Description: "Include hidden sessions in the queue: true or false. On by default."})
	QueueQuietNotifications      = add(&Setting{Key: "queue_quiet_notifications", Class: Home, Kind: Bool, Default: On, Description: "Keep agents a notification woke out of the queue unless they open their turn: true or false. On by default; needs queue flow."})
	PhoneHoldAtComputer          = add(&Setting{Key: "phone_hold_at_computer", Class: Home, Kind: Bool, Default: On, Description: "Hold phone notifications while you are at a computer running attn, and send those that still need you once you are away: true or false. On by default."})
	AnalyticsSharingEnabled      = add(&Setting{Key: "analytics.sharing_enabled", Class: Home, Kind: Bool, Description: "Upload the recorded usage analytics to attn's maintainers: true or false. Needs analytics.enabled; off by default."})
	AnalyticsShareVents          = add(&Setting{Key: "analytics.share_vents", Class: Home, Kind: Bool, Description: "Send each new attn vent, with its text, in the next upload: true or false. Off by default."})
	AnalyticsToolVents           = add(&Setting{Key: "analytics.tool_vents", Class: Home, Kind: Bool, Description: "Let new sessions also vent about their other tools, such as skills, other CLIs and harness permissions; tool vents never leave the machine: true or false. Off by default."})
	ClaudeTerminalExecutable     = add(&Setting{Key: "claude_terminal_executable", Class: Machine, Kind: Checked, Description: "Executable for Claude Code in a terminal. Empty finds the default executable on PATH."})
	CodexTerminalExecutable      = add(&Setting{Key: "codex_terminal_executable", Class: Machine, Kind: Checked, Description: "Executable for Codex in a terminal. Empty finds the default executable on PATH."})
	ModelTierOverrides           = add(&Setting{Key: "model_tier_overrides", Class: Home, Kind: Checked, Description: "The tiers you give models, as a JSON array of {harness, kind, model, tier}. kind is chat for a chat adapter's model and absent for a terminal's. Empty uses attn's tiers."})
	ProjectsDirectory            = add(&Setting{Key: "projects_directory", Class: Machine, Kind: Checked, Default: "~/projects", Description: "Folder on this machine used to discover projects. Agents start in folders under it without asking whether to trust them. Each machine has its own. Absolute or ~/ path; ~/projects by default."})
	DelegationRouting            = add(&Setting{Key: "delegation.routing", Class: Home, Kind: Checked, Default: "here", Description: "Where delegations go when neither the call nor its chain of agents names a routing: here (the caller's machine), auto (the least busy machine), a machine or a group, by name. Here by default. Needs delegation_routing_enabled."})
	UIScale                      = add(&Setting{Key: "uiScale", Class: Home, Kind: Checked, Default: "1", Description: "App interface scale, from 0.5 to 2.0. 1 by default."})
	GardenScale                  = add(&Setting{Key: "gardenScale", Class: Home, Kind: Checked, Description: "Garden text scale, from 0.5 to 2.0. Empty uses the app scale."})
	EditorExecutable             = add(&Setting{Key: "editor_executable", Class: Machine, Kind: Checked, Description: "Command to open files in your editor. Empty uses the default editor."})
	EditorInTerminalEnabled      = add(&Setting{Key: "editor_in_terminal_enabled", Class: Machine, Kind: Bool, Description: "Run your editor in a new attn terminal, for Open in editor and for text files opened from a terminal, Markdown excepted: true or false. Off by default."})
	NewSessionAgent              = add(&Setting{Key: "new_session_agent", Class: Home, Kind: Checked, Description: "Harness selected for new sessions. Empty uses the default harness."})
	Theme                        = add(&Setting{Key: "theme", Class: Home, Kind: Checked, Default: "dark", Description: "App color theme: dark, light or system. Dark by default."})
	ColorScheme                  = add(&Setting{Key: "color_scheme", Class: Home, Kind: Checked, Description: "App color scheme, by id. Empty uses attn; an unknown id's error lists the schemes."})
	ColorOverrides               = add(&Setting{Key: "color_overrides", Class: Home, Kind: Checked, Description: "Colors laid over the color scheme, as JSON: {\"dark\":{\"seed\":{...},\"ui\":{...},\"terminal\":{...}},\"light\":{...}}. Empty sets none; an unknown name's error lists the names."})
	NarrowestTileCols            = add(&Setting{Key: "narrowest_tile_cols", Class: Home, Kind: Checked, Description: "Narrowest width of a tile in a desktop's row, in terminal columns: a positive whole number. Empty uses the default of 66."})
	HoldOpensOverviewEnabled     = add(&Setting{Key: "hold_opens_overview_enabled", Class: Home, Kind: Bool, Description: "Open the overview when you hold the keys that move between tiles and step to a tile off screen: true or false. Off by default."})
	VimModeEnabled               = add(&Setting{Key: "vim_mode_enabled", Class: Home, Kind: Bool, Description: "Read markdown documents with vim keys: j and k scroll, gg and G jump to the ends, / finds, ]] and [[ step through headings; h, j, k and l move as the arrows in the delegation chain, the overview and other lists: true or false. Off by default."})
	SidebarWidth                 = add(&Setting{Key: "sidebar_width", Class: Home, Kind: Checked, Description: "Width of the open sidebar in pixels, from 200 to 600. Empty uses the default of 240."})
	IDLabels                     = add(&Setting{Key: "id_labels", Class: Home, Kind: Checked, Default: "lantern", Description: "How agent and seed ids on screen are labelled while you hold their shortcut (Cmd+L, Ctrl+Shift+L on Linux): lantern lights each id up and lists them all in a corner, name writes each name over its id. Lantern by default."})
	AsksButtonMotion             = add(&Setting{Key: "asks_button_motion", Class: Home, Kind: Checked, Default: "remind", Description: "How the title bar asks button moves while asks are open: off, arrival (when a new ask arrives), or remind (on arrival and again every asks_button_remind_seconds). Remind by default."})
	AsksButtonRemindSeconds      = add(&Setting{Key: "asks_button_remind_seconds", Class: Home, Kind: Checked, Default: "60", Description: "Seconds between asks button reminders while asks stay open: 30, 60, 120 or 300. 60 by default."})
	DesktopAudioVolume           = add(&Setting{Key: "desktop_audio_volume", Class: Home, Kind: Checked, Default: "0.7", Description: "Master volume for desktop audio cues, from 0.0 to 1.0. 0.7 by default."})
	DesktopAudioPack             = add(&Setting{Key: "desktop_audio_pack", Class: Home, Kind: Checked, Default: "subtle", Description: "Built-in sound pack for desktop audio cues: subtle, crisp or system. Subtle by default."})
	DesktopAudioChannels         = add(&Setting{Key: "desktop_audio_channels", Class: Home, Kind: Checked, Description: "Per-channel overrides for desktop audio cues as JSON: {\"approval\":{\"when\":\"always\",\"sound\":\"...\",\"volume\":0.8}, ...}. Channels: approval, error, ask, turn_owed, delegate_done. Gates: off, blurred, focused, always. Empty uses defaults."})
	AutoApproveEnabled           = add(&Setting{Key: "auto_approve_enabled", Class: Home, Kind: Bool, Default: On, Description: "Auto-approve supported agent requests: true or false."})
	QueueModeEnabled             = add(&Setting{Key: "queue_mode_enabled", Class: Home, Kind: Bool, Description: "Use queue flow across all profiles: true or false."})
	QueueCrewEnabled             = add(&Setting{Key: "queue_crew_enabled", Class: Home, Kind: Bool, Description: "Include crew sessions in the queue: true or false."})
	SidebarHarnessLogosEnabled   = add(&Setting{Key: "sidebar_harness_logos_enabled", Class: Home, Kind: Bool, Default: On, Description: "Show harness logos in the sidebar: true or false."})
	AutoSettleEnabled            = add(&Setting{Key: "auto_settle_enabled", Class: Home, Kind: Bool, Description: "Settle completed turns automatically: true or false."})
	ActivityEnabled              = add(&Setting{Key: "activity.enabled", Class: Home, Kind: Bool, Description: "Track session activity: true or false."})
	OpenSentFilesEnabled         = add(&Setting{Key: "open_sent_files_enabled", Class: Home, Kind: Bool, Default: On, Description: "Open files sent by agents: true or false."})
	HeadlessTasksEnabled         = add(&Setting{Key: "headless_tasks.enabled", Class: Home, Kind: Bool, Default: On, Description: "Run background tasks on your harness's models: true or false. An environment override takes precedence."})
	WorktreeSweepEnabled         = add(&Setting{Key: "worktree_sweep_enabled", Class: Machine, Kind: Bool, Default: On, Description: "Remove unused worktrees automatically: true or false."})
	WorktreeCleanupIdleDays      = add(&Setting{Key: "worktree_cleanup_idle_days", Class: Home, Kind: Checked, Default: "14", Description: "Days a worktree stays idle before the hourly sweep may remove it, from 1 to 365. 14 by default."})
	WorktreeSweepDirtyEnabled    = add(&Setting{Key: "worktree_sweep_dirty_enabled", Class: Machine, Kind: Bool, Description: "Let the sweep save a worktree's unfinished changes to local Git before it removes the worktree: true or false."})
	AutoSettleArmSeconds         = add(&Setting{Key: "auto_settle_arm_seconds", Class: Home, Kind: Checked, Description: "Delay before arming automatic settlement, in seconds. Empty uses the default delay."})
	AutoSettleCountdownSeconds   = add(&Setting{Key: "auto_settle_countdown_seconds", Class: Home, Kind: Checked, Description: "Automatic settlement countdown, in seconds. Empty uses the default countdown."})
	HeadlessContextWindowCap     = add(&Setting{Key: "headless_context_window_cap", Class: Home, Kind: Checked, Description: "Background model context budget in tokens, from 10000 to 2000000. Empty uses the default budget."})
	ActivityConfig               = add(&Setting{Key: "activity.config", Class: Home, Kind: Checked, Description: "Session activity tracking configuration as JSON. Empty leaves no agent selected; activity requires a selected agent."})
	ModelCallsAgent              = add(&Setting{Key: "model_calls.agent", Class: Home, Kind: Checked, Description: "Harness that answers model calls from paired senders when a call names none: claude or codex, or opencode while opencode_terminal_enabled is on. Empty uses the harness for new sessions."})
	ModelCallsModel              = add(&Setting{Key: "model_calls.model", Class: Home, Kind: Checked, Description: "Tier or model that answers model calls when a call names neither: light, standard, deep or a model id. Empty uses standard."})
	ActivityIntervals            = add(&Setting{Key: "activity.intervals", Class: Home, Kind: Checked, Description: "Activity sampling intervals as JSON. Empty uses defaults."})
	ActivityPresenceIdleSeconds  = add(&Setting{Key: "activity.presence_idle_seconds", Class: Home, Kind: Checked, Description: "Seconds without input to the computer before you count as away, from 60 to 3600. 90 by default."})
	NotebookRoot                 = add(&Setting{Key: "notebook.root", Class: Home, Kind: Checked, Scope: PerProfile, Description: "This profile's folder for the Notebook, journal and seed files, synced with outposts. Absolute or ~/ path. It must be outside attn's data folder, and neither inside nor around another profile's folder or the default folder. Changing it repoints without moving files. Empty uses the default folder."})
	NotebookAgentEdits           = add(&Setting{Key: "notebook.agent_edits", Class: Home, Kind: Checked, Description: "Default edit policy when starting a Collab session on a markdown document: suggest_all holds every agent doc edit as a suggestion, suggest_on_yours holds edits touching text you wrote and applies the rest, apply_all applies every edit. Applied edits stay marked until reviewed. Empty means suggest_on_yours, the default."})
	PullRequestOwnComments       = add(&Setting{Key: "pull_requests.own_comments", Class: Home, Kind: Checked, Scope: PerProfile, Description: "How a pull request watch treats the comments and review bodies your GitHub account wrote, and the reopened review threads you started on your own pull requests: quiet skips them, ring delivers them to the agent. Agents post as you, so quiet keeps an agent's own comments from coming back to it; ring lets you steer agents with your comments. Comments by others and state changes always reach the agent. Empty means quiet, the default."})
	GardenTenderResume           = add(&Setting{Key: "garden.tender_resume", Class: Home, Kind: Checked, Scope: PerProfile, Description: "Whether the end of a seed's wait resumes the closed session tending it: on resumes it, off never resumes a session, and the wake waits in the seed's mailbox. attn starts a session for a crew member tending a seed either way. Empty means on, the default."})
	PhonePushRoles               = add(&Setting{Key: "phone_push.roles", Class: Home, Kind: Checked, Scope: PerProfile, Description: "Which agents of this profile notify its paired phones: all, none, or a comma list of crew (the Chief and crew), orchestrator, builder, pathfinder, prototyper and other (any other agent). A session's own phone notification setting overrides it. Empty means all, the default."})
	SidebarScreen                = add(&Setting{Key: "sidebar.screen", Class: Home, Kind: Checked, Scope: PerProfile, Description: "The module screen this profile's attention queue flow shows in place of attn's own sidebar, as <module>/<screen>, such as sessions/sessions, while modules_enabled is on; the desktop flow always shows attn's own. Empty shows attn's own sidebar."})
	ShelfScreen                  = add(&Setting{Key: "shelf.screen", Class: Home, Kind: Checked, Scope: PerProfile, Description: "The module screen this profile's title bar shows as its shelf, as <module>/<screen>, while modules_enabled is on, in attn's own title bar and in a module's that has a place for the shelf. Empty shows attn's own shelf."})
	FileOpeners                  = add(&Setting{Key: "file_openers", Class: Home, Kind: Checked, Scope: PerProfile, Description: "What opens each file type in this profile while tile_calls_enabled is on, as JSON from the type to its opener, such as {\"csv\": \"tables/grid\"}: a module's screen as <module>/<screen>, notebook for an Editor tile, or system for the system's app, which takes only pdf, rst, text, txt and images. A type left out, or whose opener is gone, opens in its default. Empty leaves every type on its default."})
	FileOpenersEffective         = add(&Setting{Key: "file_openers.effective", Class: Home, Kind: Computed, Scope: PerProfile, Description: "The file types that a module's screen opens in this profile, or that file_openers names, each with its opener, default and options as JSON. Empty while tile_calls_enabled is off."})
	PhonePushAsksAlways          = add(&Setting{Key: "phone_push.asks_always", Class: Home, Kind: Checked, Scope: PerProfile, Description: "Whether asks notify this profile's paired phones even from agents phone_push.roles leaves out: on or off. A session's own phone notification setting still applies. Empty means on, the default."})
	ModuleKeys                   = add(&Setting{Key: "module.keys", Class: Home, Kind: Checked, Scope: PerProfile, Description: "The keyboard shortcuts of this profile's module commands while tile_calls_enabled is on, as JSON from <module>/<command> to a shortcut written as in keybindings_config, such as {\"tables/export\": {\"key\": \"e\", \"meta\": true, \"shift\": true}}. Customize Shortcuts writes it. Empty gives no module command a shortcut."})
	BrowserFavorites             = add(&Setting{Key: "browser.favorites", Class: Home, Kind: Checked, Scope: PerProfile, Description: "The favorites in the bar of this profile's browser tiles, in order, as JSON, such as [{\"url\": \"https://example.com/\", \"name\": \"Example\"}]. The star in a browser tile's header writes it. Empty hides the bar."})
	KeybindingsConfig            = add(&Setting{Key: "keybindings_config", Class: Home, Kind: Checked, Description: "Keyboard shortcut overrides as JSON. Empty restores default shortcuts."})
	SessionsFilters              = add(&Setting{Key: "sessions.filters", Class: Home, Kind: Checked, Description: "Saved ledger filters as JSON. Empty restores default filters."})
	CodeNavIdleStop              = add(&Setting{Key: "code_navigation_idle_stop_seconds", Class: Home, Kind: Checked, Description: "Seconds a language server keeps running after the last shown review that needs it closes, from 0 to 86400. Empty uses 300."})
	CodeNavDefinition            = add(&Setting{Key: "code_navigation_<origin>_<language>", Class: Home, Kind: Checked, Description: "How to launch the language server for a language in the repositories with this origin, as JSON: {\"command\": [...], \"extensions\": [...], \"roots\": [...], \"settings\": {...}, \"prepare\": {\"command\": [...], \"inputs\": [...]}}. Set it with `attn nav set`. Empty uses the built-in definition."})
	CodeNavSetupOffer            = add(&Setting{Key: "code_review_setup_offer_<repository>", Class: Home, Kind: Checked, Description: "Set to off to stop a review of this repository from offering to set up a language server. The s key in the review still starts setup. Use local_<absolute-path> as the suffix for this machine, or <outpost-id>_<absolute-path> for a repository on an outpost. Empty offers setup."})
	BroutConfig                  = add(&Setting{Key: "brout.config", Class: Home, Kind: Free, SetBy: "attn brout apply", Description: "brout's providers and routing list at the home, as JSON with true in place of each secret. The attention supervisor asks the routing list's models before its headless call while attention_supervisor is on, and every machine serves brout's API on brout.listen while the list has an entry. attn brout show prints it as TOML."})
	BroutSecrets                 = add(&Setting{Key: "brout.secrets", Class: Home, Kind: Secret, SetBy: "attn brout apply", Description: "The API keys and header values of brout.config's providers, kept together in the home machine's keychain when attn finds one, otherwise in attn's database; settings show only which."})
	AttnxOpenAIKey               = add(&Setting{Key: "attnx.openai_key", Class: Home, Kind: Secret, Description: "The OpenAI API key that attnx's chats use for OpenAI's models while nobody is signed in to attnx with ChatGPT, kept in the home machine's keychain when attn finds one, otherwise in attn's database; settings show only which. attn settings set attnx.openai_key - reads it from stdin. Empty removes it. Needs attnx_chat_enabled."})
	AttnxAnthropicKey            = add(&Setting{Key: "attnx.anthropic_key", Class: Home, Kind: Secret, Description: "The Anthropic API key that attnx's chats use for Claude, kept in the home machine's keychain when attn finds one, otherwise in attn's database; settings show only which. attn settings set attnx.anthropic_key - reads it from stdin. Empty removes it. Needs attnx_chat_enabled."})
	AttnxOpenCodeKey             = add(&Setting{Key: "attnx.opencode_key", Class: Home, Kind: Secret, Description: "The OpenCode API key that Attnx uses for OpenCode Go and pay as you go, kept in the home machine's keychain when attn finds one, otherwise in attn's database. attn settings set attnx.opencode_key - reads it from stdin. attn checks it with OpenCode before saving it. Empty removes it. Needs attnx_chat_enabled."})
	BroutListen                  = add(&Setting{Key: "brout.listen", Class: Machine, Kind: Checked, Default: "127.0.0.1:7979", Description: "Loopback address and port where this machine serves brout's API to its other programs while the home's brout.config has a routing entry; an outpost forwards each request to the home. 127.0.0.1:7979 by default; off turns it off."})
	BroutState                   = add(&Setting{Key: "brout.state", Class: Machine, Kind: Computed, Description: "Whether this machine serves brout's API: serving and the address, with the home it forwards to on an outpost, or off and why."})
	ReviewerModel                = add(&Setting{Key: "reviewer_model", Class: Home, Kind: Free, Description: "Review model. Empty uses the default review model."})
	TerminalExecutable           = add(&Setting{Key: "<harness>_terminal_executable", Class: Machine, Kind: Checked, Description: "Executable this harness runs in a terminal. Empty finds the default executable on PATH."})
	ChatExecutable               = add(&Setting{Key: "<harness>_chat_executable", Class: Machine, Kind: Checked, Description: "Executable this harness runs in a chat. Empty finds the default executable on PATH, else the one attn downloaded."})
	NewSessionYolo               = add(&Setting{Key: "new_session_yolo_<location>", Class: Home, Kind: Bool, Description: "Start sessions at this location with approval bypass: true or false. The local location uses new_session_yolo_local."})
	NewSessionDestination        = add(&Setting{Key: "new_session_destination_<repository>", Class: Home, Kind: Checked, Description: "New session destination for a repository: new_worktree or main_repo. Use local_<absolute-path> as the suffix for this machine, or <outpost-id>_<absolute-path> for a repository on an outpost. Empty uses the default destination."})
	DefaultTerminalModel         = add(&Setting{Key: "default_terminal_model_<harness>", Class: Home, Kind: Free, Description: "Model for new terminal sessions. Empty uses the harness default."})
	DefaultTerminalEffort        = add(&Setting{Key: "default_terminal_effort_<harness>", Class: Home, Kind: Free, Description: "Reasoning effort for new terminal sessions. Empty uses the harness default."})
	LauncherLists                = add(&Setting{Key: "launcher_lists", Class: Home, Kind: Checked, Default: LauncherListsClisFirst, Description: "What the launcher starts: clis_first (CLIs and chats, opening on CLIs), chats_first (CLIs and chats, opening on chats), clis (CLIs only) or chats (chats only). clis_first by default. Chats need chat_agents_enabled."})
	NewChatHarness               = add(&Setting{Key: "new_chat_harness", Class: Home, Kind: Checked, Description: "Harness a new chat runs when its launch names none, such as a chat the launcher starts on its default. Empty uses the first harness that runs in a chat."})
	NewChatModel                 = add(&Setting{Key: "new_chat_model", Class: Home, Kind: Free, Description: "Model a new chat starts on when its launch names no harness, by its id in new_chat_harness's chat models. A pick inside a chat changes that chat alone. Empty uses the harness's default model."})
	NewChatEffort                = add(&Setting{Key: "new_chat_effort", Class: Home, Kind: Free, Description: "Reasoning effort a new chat starts on when its launch names no harness. Empty uses the model's default."})
	YourName                     = add(&Setting{Key: "your_name", Class: Home, Kind: Free, Description: "Your name in chats: in the lines that say what you did, such as switching the model, and in what an agent reads when you refuse or stop its call. A change names you in new lines alone. Empty uses your login name on the chat's machine."})
	ChatIdleCompaction           = add(&Setting{Key: "chat_idle_compaction", Class: Home, Kind: Checked, Default: ChatIdleCompactionBeforeCacheExpires, Description: "When attn compacts an idle Claude Code chat of 200,000 tokens or more: before_cache_expires, on_return (before your next message, once the cache has expired) or never. before_cache_expires by default. Needs chat_idle_compaction_enabled."})
	BotChatShows                 = add(&Setting{Key: "bot_chat_shows", Class: Home, Kind: Checked, Default: BotChatShowsSent, Description: "What shows as a bot's messages in its chat: last (the last text it writes in a turn), sent (nothing it writes; it messages you with a tool it gets for that) or all (every text it writes). Sent by default."})
	DefaultTerminalContextCap    = add(&Setting{Key: "default_terminal_context_window_cap_<harness>", Class: Home, Kind: Checked, Description: "Context budget for new terminal sessions, from 10000 to 2000000 tokens. Empty uses the harness default."})
	SessionCostPrice             = add(&Setting{Key: "session_cost.price.<model>", Class: Home, Kind: Checked, Description: "Custom model token prices as JSON. Empty uses catalog prices."})
	SessionCostBilledAs          = add(&Setting{Key: "session_cost.billed_as.<model>", Class: Home, Kind: Checked, Description: "Billing model alias. Empty removes the alias."})
	NotebookRootEffective        = add(&Setting{Key: "notebook.root.effective", Class: Machine, Kind: Computed, Scope: PerProfile, Description: "The Notebook folder this profile uses."})
	DBLastBackupAt               = add(&Setting{Key: "db.last_backup_at", Class: Machine, Kind: Computed, Description: "Time of the last database backup."})
	HeadlessTasksEnabledStored   = add(&Setting{Key: "headless_tasks.enabled.stored", Class: Home, Kind: Computed, Description: "Stored background model task switch."})
	HeadlessTasksEnabledOverride = add(&Setting{Key: "headless_tasks.enabled.override", Class: Home, Kind: Computed, Description: "Environment override for background model tasks."})
	PluginPriorities             = add(&Setting{Key: "plugin_provider_priorities", Class: Home, Kind: Free, Internal: true})
	DisabledPlugins              = add(&Setting{Key: "disabled_plugins", Class: Machine, Kind: Free, Internal: true})
	AnalyticsSubjectSecret       = add(&Setting{Key: "analytics.subject_secret", Class: Home, Kind: Free, Internal: true})
	AnalyticsClearedAt           = add(&Setting{Key: "analytics.cleared_at", Class: Home, Kind: Free, Internal: true})
	WhatsNewDismissed            = add(&Setting{Key: "whats_new.dismissed", Class: Home, Kind: Free, Description: "Release whose What's new banner was dismissed."})
	HomeFixSeed                  = add(&Setting{Key: "home_paths.fix_seed", Class: Home, Kind: Free, Scope: PerProfile, Internal: true})
)
