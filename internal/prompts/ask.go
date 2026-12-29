package prompts

var (
	askVisualsCommands = Use("ask.visuals-commands", "content/agents/ask/visuals-commands.md")
	askVisualsModule   = Use("ask.visuals-module", "content/agents/ask/visuals-module.md")
	askVisuals         = Use("ask.visuals", "content/agents/ask/visuals.md",
		Bind("artifact", When(Enabled(artifactsEnabled), Use("ask.visuals-artifact", "content/agents/ask/visuals-artifact.md"))),
		Bind("module", When(Enabled(modulesEnabled), askVisualsModule)),
		Bind("surface", When(Enabled(modulesEnabled), Use("ask.visuals-surface", "content/agents/ask/visuals-surface.md"))),
		Bind("commands", askVisualsCommands))
	askVisualsChat = Use("ask.visuals-chat", "content/agents/ask/visuals-chat.md",
		Bind("artifact", When(Enabled(artifactsEnabled), Use("ask.visuals-chat-artifact", "content/agents/ask/visuals-chat-artifact.md"))),
		Bind("module", When(Enabled(modulesEnabled), askVisualsModule)),
		Bind("surface", When(Enabled(modulesEnabled), Use("ask.visuals-chat-surface", "content/agents/ask/visuals-chat-surface.md"))),
		Bind("commands", askVisualsCommands))
	askQuestion   = Use("ask.example-question", "content/agents/ask/example-question.md")
	askExample    = Use("ask.example", "content/agents/ask/example.md", Bind("question", askQuestion))
	askRules      = Use("ask.rules", "content/agents/ask/rules.md", Bind("visuals", askVisuals))
	askRulesChat  = Use("ask.rules-chat", "content/agents/ask/rules.md", Bind("visuals", askVisualsChat))
	askPermission = Use("ask.permission", "content/ask/permission.md")
	askHelp       = Use("ask.help-rules", "content/ask/help-rules.md", Bind("permission", askPermission), Bind("visuals", askVisuals))
	askTool       = Use("ask.tool-rules", "content/ask/tool-rules.md", Bind("permission", askPermission))
	askCLI        = Use("ask.cli", "content/agents/ask/cli.md", Bind("example", askExample))
	askHelpMore   = Use("ask.help-details", "content/ask/help-details.md", Bind("example", askExample))
	askToolMore   = Use("ask.tool-details", "content/ask/tool-details.md", Bind("question", askQuestion))
)

func askRecipient() Recipient {
	text := func(name, description string) Field { return TextField(name, description) }
	flag := func(name, description string) Condition { return Enabled(FlagField(name, description)) }
	fragment := func(name string, fields ...Field) Node {
		return template("ask."+name, "content/ask/"+name+".md", fields...)
	}
	picked := text("picked", "The labels the user picked (for a :::question-multi each is quoted, comma separated), or the formatted number for a :::question-int or :::question-number.")
	other := text("other", "The user's own answer to a choice question.")
	condition := text("condition", "The user's condition on their pick.")
	written := text("text", "The user's written answer, quoted by the adapter.")
	questionFiles := Trimmed(text("question_files", "The files the user attached to a :::question-file, rendered by the adapter: one retrieval line each in an answer, their names in a follow-up."))
	choices := Choose(flag("recommended", "The user picked the agent's recommendation alone."),
		fragment("entry-recommended", picked), fragment("entry-picked", picked))
	answer := Choose(flag("unanswered", "The user left this question unanswered."),
		fragment("entry-unanswered"),
		Compose(When(Present(picked), choices), When(Present(condition), fragment("entry-condition", condition)), When(Present(other), fragment("entry-other", other)), When(Present(written), Input(written)), When(Present(questionFiles), Input(questionFiles))))
	artifact := text("artifact", "The name of the artifact whose proposed answer the user took unchanged.")
	tookFromArtifact := fragment("entry-artifact", artifact, text("artifact_version", "The artifact's version the user saw when they took its proposal."))
	entry := Use("ask.entry", "content/ask/entry.md",
		Bind("index", Input(text("index", "The question's position, from 1."))),
		Bind("prompt", Input(text("prompt", "The question as the agent asked it."))),
		Bind("answer", Compose(answer, When(Present(artifact), tookFromArtifact))))
	entries := ProducedBy(text("entries", "Each question's entry in order, joined by the adapter."), "ask/entry")
	note := text("note", "The user's note, quoted by the adapter.")
	files := Trimmed(ProducedBy(text("files", "The files the answer carried, one retrieval line each, rendered by the adapter."), "session/quick-capture-file"))
	runs := text("runs", "One line per run of the ask's command blocks, and one per block never opened, rendered by the adapter.")
	artifactsSeen := text("artifacts_seen", "One line per artifact of the ask the user opened in the app they answered from, with the version it showed when they sent, rendered by the adapter.")
	rest := func() Node {
		return Compose(
			When(Present(note), fragment("note", note)),
			When(Present(files), Use("ask.files", "content/ask/files.md", Bind("files", Input(files)))),
			When(Present(artifactsSeen), Use("ask.artifacts-seen", "content/ask/artifacts-seen.md", Bind("artifacts_seen", Input(artifactsSeen)))),
			When(Present(runs), Use("ask.runs", "content/ask/runs.md", Bind("runs", Input(runs)))))
	}
	botQuestion := text("question", "The question as the bot asked it, on one line.")
	botAnswer := text("answer", "What the user picked, wrote and attached for the question, joined by the adapter.")
	client := text("client", "Name of the MCP client that answered in its own name; absent when the answer is the user's.")
	answerer := Bind("answerer", Choose(Present(client), fragment("answer-from-client", client), fragment("answer-from-user")))
	botLine := Choose(Present(botAnswer),
		Use("ask.answer-bot", "content/ask/answer-bot.md", answerer, Bind("question", Input(botQuestion)), Bind("answer", Input(botAnswer))),
		Use("ask.answer-bot-unanswered", "content/ask/answer-bot-unanswered.md", answerer, Bind("question", Input(botQuestion))))
	botLines := ProducedBy(text("lines", "Each question's line in order, joined by the adapter."), "ask/answer-bot-line")
	botReply := Compose(When(Present(botLines), Input(botLines)), rest())
	answeredAsk := text("ask_id", "Ask ID.")
	reply := Use("ask.answer", "content/ask/answer.md",
		Bind("closing", Choose(Present(client), fragment("answer-closing-client", client, answeredAsk), fragment("answer-closing-user", answeredAsk))),
		answerer,
		Bind("subject", Input(text("subject", "Quoted ask subject."))),
		Bind("ask_id", Input(answeredAsk)),
		Bind("body", Compose(
			When(Present(entries), Input(entries)),
			rest())))
	block := func() Node { return Input(text("block", "The block's number among the ask's command blocks, from 1.")) }
	amend := Use("ask.command-amend", "content/ask/command-amend.md", Bind("ask_id", Input(text("ask_id", "Ask ID."))))
	runNumber := text("run", "The run's number among the block's runs, from 2; absent for its first run.")
	tail := Trimmed(text("tail", "The run's last lines, quoted by the adapter, with what looks like a secret redacted."))
	filePath := text("path", "The file the block names with file=, as the block names it.")
	carried := Trimmed(ProducedBy(text("file", "The file attn carried home from the block's machine, one retrieval line, rendered by the adapter."), "session/quick-capture-file"))
	fileMissing := text("file_missing", "Why attn did not carry the file the block names, as a sentence.")
	commandEnded := Use("ask.command-ended", "content/ask/command-ended.md",
		Bind("subject", Input(text("subject", "Quoted ask subject."))),
		Bind("ask_id", Input(text("ask_id", "Ask ID."))),
		Bind("block", block()),
		Bind("machine", Input(text("machine", "The machine the block ran on."))),
		Bind("folder", Input(text("folder", "The folder the block ran in."))),
		Bind("status", Input(text("status", "The status of the line's last statement, such as exit 2."))),
		Bind("duration", Input(text("duration", "How long the line ran, such as 0.4 s."))),
		Bind("body", Compose(
			When(Present(runNumber), fragment("command-run", runNumber)),
			When(Present(tail), fragment("command-tail", tail)),
			When(flag("redacted", "attn changed the last lines to hide what looks like a secret."), fragment("command-redacted")),
			When(Present(carried), fragment("command-file", filePath, carried)),
			When(Present(fileMissing), Use("ask.command-file-missing", "content/ask/command-file-missing.md", Bind("path", Input(filePath)), Bind("why", Input(fileMissing)))),
			amend)))
	commandRefused := Use("ask.command-refused", "content/ask/command-refused.md",
		Bind("subject", Input(text("subject", "Quoted ask subject."))),
		Bind("ask_id", Input(text("ask_id", "Ask ID."))),
		Bind("block", block()),
		Bind("machine", Input(text("machine", "The machine the block was to run on."))),
		Bind("why", Input(text("why", "Why nothing ran: the shell that refused the block with its own words quoted, or why attn did not press Enter, as a sentence."))),
		Bind("amend", amend))
	commandUnseen := Use("ask.command-unseen", "content/ask/command-unseen.md",
		Bind("subject", Input(text("subject", "Quoted ask subject."))),
		Bind("ask_id", Input(text("ask_id", "Ask ID."))),
		Bind("block", block()),
		Bind("machine", Input(text("machine", "The machine the block was to run on."))),
		Bind("why", Input(text("why", "Why attn could not tell how the run ended, as a sentence."))),
		Bind("amend", amend))
	defaultDue := Use("ask.default-due", "content/ask/default-due.md",
		Bind("subject", Input(text("subject", "Quoted ask subject."))),
		Bind("ask_id", Input(text("ask_id", "Ask ID."))),
		Bind("prompt", Input(text("prompt", "The question that names the default, as the agent asked it."))),
		Bind("choice", Input(text("choice", "The default choice's label."))))
	followUp := Use("ask.follow-up", "content/ask/follow-up.md",
		Bind("subject", Input(text("subject", "Quoted ask subject."))),
		Bind("ask_id", Input(text("ask_id", "Ask ID."))),
		Bind("text", Input(text("text", "The user's follow-up, quoted by the adapter."))))
	followUpBot := Use("ask.follow-up-bot", "content/ask/follow-up-bot.md",
		Bind("subject", Input(text("subject", "The ask's subject, on one line."))),
		Bind("text", Input(text("text", "The user's follow-up, as they wrote it."))))
	dismissed := Use("ask.dismissed", "content/ask/dismissed.md",
		Bind("subject", Input(text("subject", "Quoted ask subject."))),
		Bind("ask_id", Input(text("ask_id", "Ask ID."))))
	answeredBy := Use("ask.answered-by", "content/ask/answered-by.md", Bind("client", Input(client)))
	worker := Bind("worker", Quoted(text("worker", "The name of the worker that asked.")))
	routine := text("routine", "The routine that handed the question over, by its name. Empty when the question comes to the first chat that gets it.")
	askedBy := Bind("worker", Join(" ", Quoted(text("worker", "The name of the worker that asked.")),
		When(Present(routine), Use("ask.worker-question-routine", "content/ask/worker-question-routine.md", Bind("routine", Quoted(routine))))))
	workerQuestion := Use("ask.worker-question", "content/ask/worker-question.md", askedBy,
		Bind("ask_id", Input(text("ask_id", "Ask ID."))),
		Bind("question", Input(text("question", "What the ask says and asks, with a line for each choice, joined by the adapter."))))
	workerAnswer := Use("ask.worker-answer", "content/ask/worker-answer.md", worker,
		Bind("ask_id", Input(text("ask_id", "Ask ID."))),
		Bind("answer", Input(ProducedBy(text("answer", "The user's answer, one line for each question."), "ask/answer-bot"))))
	closedWithWorker := Use("ask.closed-with-worker", "content/bot-workers/ask-closed.md",
		Bind("subject", Input(text("subject", "Quoted ask subject."))),
		Bind("ask_id", Input(text("ask_id", "Ask ID."))))
	bot := Bind("bot", Input(text("bot", "The name of the bot that answered.")))
	answerFromBot := Use("ask.answer-from-bot", "content/ask/answer-from-bot.md", bot,
		Bind("subject", Input(text("subject", "Quoted ask subject."))),
		Bind("ask_id", Input(text("ask_id", "Ask ID."))),
		Bind("answer", Input(text("answer", "The bot's answer, as it wrote it."))))
	answeredByBot := Use("ask.answered-by-bot", "content/ask/answered-by-bot.md", bot)
	answered := text("answer", "The answer or follow-up as the ask's own addressee would have read it.")
	seedID := text("seed_id", "The seed the ask is about.")
	toChief := Use("ask.to-chief", "content/ask/to-chief.md",
		Bind("asker", Input(text("asker", "The name of the session that asked."))),
		Bind("why", Input(text("why", "Why no agent takes the reply, as a clause."))),
		Bind("body", Compose(
			When(Present(seedID), fragment("to-chief-seed", seedID, text("seed_title", "Quoted seed title."))),
			Input(answered))))
	return Recipient{ID: "ask", Description: "Asks: questions an agent asks the user through attn, and the answers that come back.", Events: []Event{
		On("rules", "message_fragment", "Launch guidance for every session that launched with asks, whether it asks through attn's tools or the CLI: when to ask, how to write for a cold reader, and which visual to show.", askRules),
		On("cli", "message_fragment", "Launch guidance for a session that launched with asks and asks through the CLI: the attn ask syntax with a worked example.", askCLI),
		On("help-rules", "message_fragment", "When to ask, how to write for a cold reader, and which visual to show, for attn ask --help. Launch instructions that cover asks have them in their ask rules.", askHelp),
		On("tool-rules", "message_fragment", "When to ask and how far an answer's permission goes, for the ask tool's description, whose readers may have no launch instructions.", askTool),
		On("help-details", "message_fragment", "The rest of attn ask --help after the markdown's syntax: a worked example, which seed an ask is about, images, and what to do after asking.", askHelpMore),
		On("tool-details", "message_fragment", "The rest of the ask tool's description after the markdown's syntax: a worked question and where image paths resolve. Launch rules and the ask reference say the rest.", askToolMore),
		On("answer", "inbox_content", "The user's answer, typed into the conversation of the ask's addressee: the seed's tender, or the asking agent when the ask is about no seed. A seed also keeps it as a note. The adapter validates answers against the ask.", reply),
		On("answer-bot", "inbox_content", "The user's answer to an ask that a bot opened from its own chat, which reaches the bot as the user's message in that chat.", botReply),
		On("answer-bot-line", "message_fragment", "One question of a bot's own ask and the user's answer to it.", botLine),
		On("dismissed", "message_fragment", "That the user dismissed an ask without questions. It is a note on the ask's seed, and what attn ask show says of the ask afterward. No agent is woken with it.", dismissed),
		On("answered-by", "message_fragment", "Who answered an ask when an MCP client did, in its own name: the first line of the answer that attn ask show prints.", answeredBy),
		On("worker-question", "user_message", "A worker's question, handed to its bot as attn's note before the user sees it: in the chat that started the worker, a routine's or the bot's own, and in the bot's own when a routine handed it over.", workerQuestion),
		On("worker-answer", "user_message", "The user's answer to a worker's question that reached the user, handed to the worker's bot as attn's note. The worker gets the answer itself.", workerAnswer),
		On("closed-with-worker", "inbox_content", "That a question of a bot's worker closed with the worker's session. It waits in the worker's inbox until the worker comes back.", closedWithWorker),
		On("answer-from-bot", "inbox_content", "A bot's answer for the user to a question of its worker, typed into the worker's conversation.", answerFromBot),
		On("answered-by-bot", "message_fragment", "That a bot answered its worker's ask for the user: the first line of the answer that attn ask show prints.", answeredByBot),
		On("follow-up", "inbox_content", "The user's follow-up on an ask they already answered or dismissed, typed into the conversation of whoever holds the ask now, as the answer was. A seed also keeps it as a note.", followUp),
		On("follow-up-bot", "inbox_content", "The user's follow-up on an answered ask that a bot opened from its own chat, which reaches the bot as the user's message in that chat.", followUpBot),
		On("entry", "message_fragment", "One question and the user's answer to it.", entry),
		On("entry-answer", "message_fragment", "The user's answer to one question, without the question: what a follow-up ask shows the user under the earlier question.", answer),
		On("to-chief", "inbox_content", "The user's answer or follow-up to a stranded ask, sent to the profile's Chief because no agent would take it. It names the asker, the seed and why the reply came to the Chief, then carries the reply as the addressee would have read it.", toChief),
		On("command-ended", "inbox_content", "A notice to the ask's addressee while the ask is open: the user opened one of its command blocks, attn ran it, and the typed line ended. It carries the status of the line's last statement and its duration, the last lines when the block asks with report=tail, and the file the block names with file=, or why attn did not carry it.", commandEnded),
		On("command-refused", "inbox_content", "A notice to the ask's addressee while the ask is open: the user opened one of its command blocks and nothing ran: the block's shell refused it, or attn typed it without pressing Enter.", commandRefused),
		On("command-unseen", "inbox_content", "A notice to the ask's addressee while the ask is open: the user opened one of its command blocks and attn cannot tell how its run ended.", commandUnseen),
		On("default-due", "inbox_content", "A notice to the ask's addressee once its default falls due with no answer: the agent goes with the default, and the ask stays open.", defaultDue),
	}}
}
