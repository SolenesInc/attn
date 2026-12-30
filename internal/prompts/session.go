package prompts

import (
	"embed"
	"io/fs"
	"slices"
	"strconv"
	"sync"
)

//go:embed content
var content embed.FS

var (
	selfReportPullRequests = FlagField("self_report_pull_requests", "Ask the agent to record PRs when the harness cannot report them.")
	gardenAvailable        = FlagField("garden_available", "Include Garden guidance.")
	gardenBeds             = Trimmed(TextField("garden_beds", "Comma-separated curated bed names in the session's profile."))
	asksEnabled            = FlagField("asks_enabled", "Include ask guidance when the session launched with asks.")
	ventEnabled            = FlagField("vent_enabled", "Include vent guidance when the session launched with usage analytics on.")
	toolVentsEnabled       = FlagField("tool_vents_enabled", "Offer tool vents when the session launched with analytics.tool_vents on.")
	modulesEnabled         = FlagField("modules_enabled", "Offer module screens and surfaces in chat presentation and ask guidance when the session launched with modules_enabled on.")
	artifactsEnabled       = FlagField("artifacts_enabled", "Offer artifacts in chat presentation and ask guidance when the session launched with artifacts_enabled on.")
	botName                = Trimmed(TextField("bot_name", "The bot whose bot chat this session is, by its name."))
	botID                  = Trimmed(TextField("bot_id", "That bot's id, which stays through a rename."))
	botFolder              = Trimmed(TextField("bot_folder", "That bot's bot folder."))
	botSkills              = Trimmed(TextField("bot_skills", "The list of that bot's skills, one line for each, empty for none."))
	botMemory              = Trimmed(TextField("bot_memory", "Facts in that bot's memory, one line for each."))
	botFactsShown          = TextField("bot_facts_shown", "How many facts the note holds.")
	botFactsTotal          = TextField("bot_facts_total", "How many facts the bot remembers.")
	botInstructions        = Trimmed(TextField("bot_instructions", "That bot's instructions, as the bot or the user last wrote them."))
	botChat                = FlagField("bot_chat", "This session is the bot chat, where the user talks with that bot, and not one of the bot's routine chats.")
	botInstructionsCleared = FlagField("bot_instructions_cleared", "That bot's instructions were cleared after it had some.")
	chatSession            = FlagField("chat_session", "The session runs in a chat tile rather than a terminal.")
	botWorker              = FlagField("bot_worker", "This session is a worker that a bot started, itself or through its routine or another worker, and its opening holds its rules.")
	profileInstructions    = Trimmed(TextField("profile_instructions", "The instructions that the user wrote for every agent of the session's profile, empty while the profile has none of its own."))
	profileInstructionsCut = FlagField("profile_instructions_cut", "That text is longer than attn sends, so the launch carries only its start.")
	crewPriming            = ProducedBy(Trimmed(TextField("crew_priming", "Rendered crew identity and predecessor letter, supplied by internal/crew.")), "crew/priming")
)

var claudeCodePeerTools = FlagField("claude_code_peer_tools", "The session's harness is Claude Code, whose own tools list and message Claude Code sessions.")

var agentToolsCarried = FlagField("agent_tools", "The session's harness received attn's tools, so the launch leaves out the CLI teaching of every family the tools offer.")

var (
	shellHints = Trimmed(TextField("shell_hints", "When to use each shell command, from the command catalog. A launch that carries attn's tools lists only commands no tool offers."))
	toolHints  = Trimmed(TextField("tool_hints", "When to use each of attn's tools, from the command catalog."))
)

var intentMap = Trimmed(TextField("intent_map", "The map of attn's tools, when the launch carries it instead of attn's MCP server."))

func exceptBotWorker(node Node) Node { return Choose(Enabled(botWorker), Compose(), node) }

func toolsOr(tools, cli Node) Node { return Choose(Enabled(agentToolsCarried), tools, cli) }

func cliTeaching(node Node, families ...string) Node {
	for _, family := range families {
		offered, known := catalogFamilies[family]
		if !known {
			panic("prompts: the catalog has no family " + strconv.Quote(family))
		}
		if !offered {
			return node
		}
	}
	return Choose(Enabled(agentToolsCarried), Compose(), node)
}

func attnMapPart(name string) Node {
	return Exact(Use("session.attn-map."+name, "content/everyone/session/attn-map/"+name+".md"))
}

func attnMapNode(hints Field, bullets ...Node) Node {
	head := Exact(Use("session.attn-map", "content/agents/session/attn-map.md"))
	return Compose(Trim(Join("", append([]Node{head}, bullets...)...)), When(Present(hints), Input(hints)))
}

func forSurface(id, path string) Node {
	return Choose(Enabled(agentToolsCarried), Use(id+"-tools", path+"-tools.md"), Use(id+"-cli", path+"-cli.md"))
}

func gardenRulesWith(words func(id, path string) Node, naming Node) Node {
	bind := func(name string) Binding {
		return Bind(name, words("session.garden."+name, "content/everyone/garden/"+name))
	}
	return Use("session.garden", "content/agents/garden.md", bind("ids"), bind("guide"), bind("search"), bind("planting"), Bind("naming", naming))
}

func cliWords(id, path string) Node { return Use(id+"-cli", path+"-cli.md") }

var (
	namingAgents       = Use("session.garden.naming-agents", "content/everyone/garden/naming-agents.md")
	linkRule           = Use("session.link-rule", "content/everyone/link-rule.md")
	terminalMention    = Use("session.garden.mention-terminal", "content/agents/garden/mention-terminal.md")
	delegationBoundary = Use("delegation.boundary", "content/agents/delegation-boundary.md", Bind("read_reference", Choose(Enabled(agentToolsCarried),
		Use("delegation.boundary-tools", "content/agents/delegation-boundary/tools.md"),
		Use("delegation.boundary-cli", "content/agents/delegation-boundary/cli.md"))))
	agentGuidance = Compose(
		forSurface("session.agent", "content/agents/agent"),
		cliTeaching(Trim(Join(" ",
			Use("session.agent-reach", "content/everyone/agent-reach.md"),
			Use("session.rename-session", "content/agents/session/rename-session.md"))), "agent", "session"),
		When(Enabled(claudeCodePeerTools), Use("session.claude-code-peer-tools", "content/everyone/claude-code-peer-tools.md")),
		exceptBotWorker(Choose(Present(botName), Compose(), Use("session.agent-trust", "content/agents/agent-trust.md"))),
		Choose(Enabled(chatSession), Compose(), Use("session.file-paths", "content/everyone/session/file-paths.md")),
		Choose(Enabled(botChat), Compose(Use("session.bot-workers", "content/bot-chats/bot-workers.md", Bind("folder", Input(botFolder))), Use("session.other-bots", "content/bot-chats/other-bots.md")),
			Choose(Present(botName), Use("session.bot-routine-workers", "content/bot-routines/workers.md", Bind("folder", Input(botFolder))), exceptBotWorker(delegationBoundary))))
	botSkillList     = Choose(Present(botSkills), Input(botSkills), Use("session.bot-skills-none", "content/bots/skills-none.md"))
	chatPresentation = Use("session.chat-presentation", "content/agents/chat/presentation.md",
		Bind("open_tell", forSurface("session.chat-open-tell", "content/agents/chat/open-tell")),
		Bind("artifact", When(Enabled(artifactsEnabled), Use("session.chat-presentation-artifact", "content/agents/chat/presentation-artifact.md"))),
		Bind("surface", When(Enabled(modulesEnabled), Use("session.chat-presentation-surface", "content/agents/chat/presentation-surface.md"))))
	quickCaptureGuidance = Use("session.quick-capture-guidance", "content/crew/quick-capture.md")
	crewCleared          = toolsOr(Use("crew.cleared-tools", "content/crew/cleared-tools.md"), Use("crew.cleared", "content/crew/cleared.md"))
	gardenRules          = gardenRulesWith(forSurface, Join(" ", namingAgents, Choose(Enabled(chatSession), linkRule, terminalMention)))
	gardenCLI            = Use("session.garden-cli", "content/agents/garden-cli.md")
	profileBeds          = Use("session.garden-beds", "content/everyone/garden/beds.md", Bind("beds", Input(gardenBeds)))
	gardenGuidance       = Compose(gardenRulesWith(cliWords, namingAgents), gardenCLI)
	queueGuidance        = Use("session.queue", "content/agents/session/queue.md")
	attnMap              = attnMapNode(shellHints, attnMapPart("cli"), attnMapPart("skill"))
	toolsAttnMap         = attnMapNode(toolHints, attnMapPart("tools"), attnMapPart("tools-skill"))
	launchAttnMap        = attnMapNode(shellHints, toolsOr(attnMapPart("tools"), attnMapPart("cli")), cliTeaching(attnMapPart("skill"), "skill"))
	pullRequestGuidance  = Use("session.pull-request-guidance", "content/agents/session/pull-request-guidance.md")
	ventGuidance         = Compose(
		Use("session.vent-guidance", "content/agents/session/vent-guidance.md"),
		Choose(Enabled(toolVentsEnabled),
			Use("session.vent-tools", "content/agents/session/vent-tools.md"),
			Use("session.vent-attn-only", "content/agents/session/vent-attn-only.md")),
		Use("session.vent-rules", "content/agents/session/vent-rules.md"))
)

var session = Recipient{
	ID:          "session",
	Description: "Working session: launch instructions and later notifications. Harness-owned context remains outside this catalog.",
	Events: []Event{
		On("launch", "launch_instructions",
			"hooks.Launch.Instructions: Claude appends system instructions; Codex sets developer instructions; capable plugins receive launch instructions. Triggering and delivery remain with the existing adapters.",
			Compose(
				When(Present(botName), Compose(
					Use("session.bot-tools", "content/bots/bot-tools.md",
						Bind("name", Input(botName)), Bind("id", Input(botID)), Bind("folder", Input(botFolder)), Bind("card", Choose(Enabled(botChat), Use("session.bot-ask-card", "content/bot-chats/bot-ask-card.md"), Use("session.bot-routine-ask-card", "content/bot-routines/ask-card.md"))),
						Bind("what_shows", Choose(Enabled(botChat), Use("session.bot-shows-sent", "content/bot-chats/bot-shows-sent.md"), Use("session.bot-shows-all", "content/bot-routines/bot-shows-all.md")))),
					When(Enabled(botInstructionsCleared), Use("session.bot-instructions-cleared", "content/bots/bot-instructions-cleared.md")),
					Choose(Present(botInstructions),
						Use("session.bot-instructions", "content/bots/bot-instructions.md", Bind("instructions", Input(botInstructions))),
						When(Enabled(botChat), Use("session.bot-interview-tools", "content/bot-chats/bot-interview-tools.md", Bind("id", Input(botID)), Bind("folder", Input(botFolder))))),
					Use("session.bot-memory", "content/bots/memory.md"),
					Use("session.bot-skills", "content/bots/skills.md", Bind("folder", Input(botFolder)),
						Bind("in_chat", When(Enabled(botChat), Use("session.bot-chat-skills", "content/bot-chats/skills.md"))),
						Bind("skills", botSkillList)),
				)),
				When(Present(crewPriming), Compose(crewCleared, Input(crewPriming), quickCaptureGuidance)),
				launchAttnMap,
				When(Present(intentMap), Input(intentMap)),
				agentGuidance,
				When(Enabled(gardenAvailable), Choose(Enabled(botChat),
					Use("session.bot-seeds-agents-bots", "content/bot-chats/bot-seeds-agents-bots.md", Bind("link_rule", linkRule)),
					Compose(
						gardenRules,
						cliTeaching(gardenCLI, "seed"),
						When(Present(gardenBeds), profileBeds),
					))),
				cliTeaching(queueGuidance, "turn", "agent"),
				When(Enabled(chatSession), Choose(Present(botName), Compose(), exceptBotWorker(chatPresentation))),
				When(Enabled(asksEnabled), Compose(Choose(Present(botName), Compose(), exceptBotWorker(Choose(Enabled(chatSession), askRulesChat, askRules))), cliTeaching(askCLI, "ask"))),
				When(Enabled(ventEnabled), cliTeaching(ventGuidance, "vent")),
				When(Enabled(selfReportPullRequests), cliTeaching(pullRequestGuidance, "pr")),
				When(Present(profileInstructions), Compose(
					Use("session.profile-instructions", "content/everyone/session/profile-instructions.md", Bind("instructions", Input(profileInstructions))),
					When(Enabled(profileInstructionsCut), Use("session.profile-instructions-cut", "content/everyone/session/profile-instructions-cut.md")))),
			)),
		On("attn-map", "cli_output", "attn skill and attn --help: what attn offers and where to learn more.", attnMap),
		On("attn-map-tools", "cli_output", "skill with no arguments, called through attn's tools: what attn offers and where to learn more.", toolsAttnMap),
		On("seed-files", "cli_output", "attn seed show, under a seed's files.", Use("session.seed-files", "content/session/seed-files.md")),
		On("garden-guidance", "message_fragment", "Garden instructions.", gardenGuidance),
		On("codex-opened", "instructions",
			"Developer note appended to each new shared Codex conversation. It writes the conversation to disk at once; Codex resumes only conversations on disk, so a terminal reconnecting after a restart keeps it.",
			Use("session.codex-opened", "content/session/codex-opened.md")),
	},
}

var builtin = sync.OnceValue(mustCatalog)

func mustCatalog() *Catalog {
	catalog, err := Load(content)
	if err != nil {
		panic(err)
	}
	return catalog
}

func Builtin() *Catalog { return builtin() }

func Load(files fs.FS) (*Catalog, error) { return New(files, Definitions()...) }
func Files() fs.FS                       { return content }

type Launch struct {
	SelfReportPullRequests bool
	Garden                 bool
	GardenBeds             string
	Asks                   bool
	Vent                   bool
	ToolVents              bool
	Settings               []string
	Chat                   bool
	Crew                   string
	Bot                    LaunchBot
	BotWorker              bool
	AgentTools             bool
	IntentMap              string
	ClaudeCodePeerTools    bool
	ProfileInstructions    LaunchProfileInstructions
}

type LaunchProfileInstructions struct {
	Text string
	Cut  bool
}

type LaunchBot struct {
	ID           string
	Name         string
	Folder       string
	Instructions string
	Skills       string
	Cleared      bool
	InBotChat    bool
}

func (l Launch) on(setting string) bool { return slices.Contains(l.Settings, setting) }

func (l Launch) Values() Values {
	return Values{
		selfReportPullRequests.Name: strconv.FormatBool(l.SelfReportPullRequests),
		gardenAvailable.Name:        strconv.FormatBool(l.Garden),
		gardenBeds.Name:             l.GardenBeds,
		asksEnabled.Name:            strconv.FormatBool(l.Asks),
		ventEnabled.Name:            strconv.FormatBool(l.Vent),
		toolVentsEnabled.Name:       strconv.FormatBool(l.ToolVents),
		modulesEnabled.Name:         strconv.FormatBool(l.on(modulesEnabled.Name)),
		artifactsEnabled.Name:       strconv.FormatBool(l.on(artifactsEnabled.Name)),
		shellHints.Name:             l.ShellHints(),
		chatSession.Name:            strconv.FormatBool(l.Chat),
		crewPriming.Name:            l.Crew,
		botName.Name:                l.Bot.Name,
		botID.Name:                  l.Bot.ID,
		botFolder.Name:              l.Bot.Folder,
		botInstructions.Name:        l.Bot.Instructions,
		botSkills.Name:              l.Bot.Skills,
		botInstructionsCleared.Name: strconv.FormatBool(l.Bot.Cleared),
		botChat.Name:                strconv.FormatBool(l.Bot.InBotChat),
		botWorker.Name:              strconv.FormatBool(l.BotWorker),
		agentToolsCarried.Name:      strconv.FormatBool(l.AgentTools),
		intentMap.Name:              l.IntentMap,
		claudeCodePeerTools.Name:    strconv.FormatBool(l.ClaudeCodePeerTools),
		profileInstructions.Name:    l.ProfileInstructions.Text,
		profileInstructionsCut.Name: strconv.FormatBool(l.ProfileInstructions.Cut),
	}
}

func (l Launch) Instructions() string {
	result, err := Builtin().Render("session", "launch", l.Values())
	if err != nil {
		panic(err)
	}
	return result.Text
}
