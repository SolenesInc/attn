package prompts

var (
	brief            = TextField("brief", "Configured task or delegation brief.")
	seedTitle        = TextField("seed_title", "Title of the session's stake.")
	seedID           = TextField("seed_id", "The session's stake, if it has one.")
	checkIDs         = TextField("check_ids", "The stake's checks, such as \"C3, C4 and the plot's shared C1\"; blank when it has none.")
	localReview      = FlagField("local_review", "The automation permits only a local review.")
	automationsQueue = FlagField("automations_queue", "The run is in the automations queue: its automation's join_queue was off when attn delivered the run.")
	openTurn         = toolsOr(Use("automation.open-turn-tools", "content/automation/open-turn-tools.md"), Use("automation.open-turn", "content/automation/open-turn.md"))
	inQueue          = Join(" ", Use("automation.in-queue", "content/automation/in-queue.md"), openTurn)
	runID            = TextField("run_id", "The automation run that carries the occurrence.")
	hasTarget        = FlagField("has_target", "A local review has structured pull request identity.")
	inputPath        = TextField("input_path", "Path to untrusted occurrence data.")
	automationName   = TextField("definition", "Automation name.")
	newestTalk       = TextField("newest", "What the user and the bot said in the bot chat since the routine last ran, oldest first, with what others changed in the routine at its place; blank when nothing.")
	reverted         = FlagField("reverted", "The one change was the user's Revert of the bot's change.")
	linesRemoved     = TextField("removed", "The lines others removed that are still gone, one per line; blank when none.")
	linesAdded       = TextField("added", "The lines others added that are still there, one per line; blank when none.")
	somethingRemoved = FlagField("something_removed", "Lines were removed, or attn no longer keeps the text from before the change.")
	occurrenceData   = Use("automation.data", "content/automation/data.md", Bind("input_path", Input(inputPath)))
	requestID        = TextField("request_id", "The failed delegation's request id.")
	workerName       = TextField("name", "The closed worker's name.")
	failure          = TextField("failure", "Why the delegation failed, as the operation records it.")
	redelegate       = TextField("redelegate", "The command that delegates the seed again, such as `attn delegate --seed s-7k3f9m --handover`.")
	leafIdentity     = Use("delegation.identity", "content/delegation/identity.md")
	seedCompletion   = Choose(Present(checkIDs),
		toolsOr(Use("delegation.seed-checks-tools", "content/agents/delegation/seed-checks-tools.md", Bind("check_ids", Input(checkIDs))),
			Use("delegation.seed-checks", "content/agents/delegation/seed-checks.md", Bind("check_ids", Input(checkIDs)))),
		Use("delegation.seed-no-checks", "content/agents/delegation/seed-no-checks.md"))
	workerBot           = TextField("bot", "The bot whose worker the delegate is, by its name; blank for any other delegate.")
	workerBotFolder     = TextField("folder", "That bot's bot folder.")
	workerIdentity      = When(Present(workerBot), Use("delegation.worker", "content/bot-workers/worker.md", Bind("bot", Input(workerBot)), Bind("folder", Input(workerBotFolder))))
	seedContract        = toolsOr(seedContractText("delegation.seed-tools", "content/agents/delegation/seed-tools.md"), seedContractText("delegation.seed", "content/agents/delegation/seed.md"))
	authorization       = TextField("authorization", "The task's authorization as stored on the seed: how far the user lets the task go.")
	authorizationSetter = TextField("set_by", "Name of the session, crew member or MCP client that set the authorization; blank when the user set it in the app.")
	authorizationRule   = Use("delegation.authorization-rule", "content/agents/delegation/authorization-rule.md")
	authorizationLine   = Join("\n", Choose(Present(authorizationSetter),
		Use("delegation.authorization", "content/agents/delegation/authorization.md", Bind("set_by", Input(authorizationSetter)), Bind("authorization", Input(authorization))),
		Use("delegation.authorization-from-user", "content/everyone/delegation/authorization-from-user.md", Bind("authorization", Input(authorization)))),
		authorizationRule)
	previousAuthorization  = TextField("previous", "The words the change replaces or removes.")
	authorizationChangedBy = When(Present(authorizationSetter),
		Use("delegation.authorization-set-by", "content/delegation/authorization-set-by.md", Bind("set_by", Input(authorizationSetter))))
	authorizationUpdate = Use("delegation.authorization-update", "content/delegation/authorization-update.md",
		Bind("seed_id", Input(seedID)), Bind("seed_title", Quoted(seedTitle)), Bind("set_by", authorizationChangedBy),
		Bind("authorization", Quoted(authorization)), Bind("rule", authorizationRule),
		Bind("replaces", When(Present(previousAuthorization),
			Exact(Use("delegation.authorization-replaces", "content/delegation/authorization-replaces.md", Bind("previous", Quoted(previousAuthorization)))))),
		Bind("delegated", authorizationDelegated))
	authorizationCleared = Use("delegation.authorization-cleared", "content/delegation/authorization-cleared.md",
		Bind("seed_id", Input(seedID)), Bind("seed_title", Quoted(seedTitle)), Bind("removed_by", When(Present(authorizationSetter),
			Use("delegation.authorization-removed-by", "content/delegation/authorization-removed-by.md", Bind("set_by", Input(authorizationSetter))))),
		Bind("previous", Quoted(previousAuthorization)), Bind("delegated", authorizationDelegated))
	authorizationDelegated = toolsOr(Use("delegation.authorization-delegated-tools", "content/delegation/authorization-delegated-tools.md"),
		Use("delegation.authorization-delegated", "content/delegation/authorization-delegated.md"))
	automationTarget = template("automation.target", "content/automation/target.md",
		TextField("definition", "Quoted automation name."),
		TextField("repository", "Repository identity."), TextField("number", "Pull request number."),
		TextField("url", "Pull request URL."), TextField("head_sha", "Checked-out head."), inputPath)
)

func closeWhenDone(needsUser Node) Node {
	return toolsOr(Use("automation.close-when-done-tools", "content/automation/close-when-done-tools.md", Bind("needs_user", needsUser)),
		Use("automation.close-when-done", "content/automation/close-when-done.md", Bind("needs_user", needsUser)))
}

func seedContractText(id, source string) Node {
	return Use(id, source, Bind("seed_id", Input(seedID)), Bind("seed_title", Input(seedTitle)), Bind("completion", seedCompletion))
}

func template(id, source string, fields ...Field) Node {
	bindings := make([]Binding, 0, len(fields))
	for _, field := range fields {
		bindings = append(bindings, Bind(field.Name, Input(field)))
	}
	return Use(id, source, bindings...)
}

var (
	changeRemoved = template("automation.change-removed", "content/automation/change-removed.md", linesRemoved)
	changeAdded   = Choose(Enabled(reverted),
		template("automation.change-restored", "content/automation/change-restored.md", linesAdded),
		template("automation.change-added", "content/automation/change-added.md", linesAdded))
	changeNoLongerApplies = Use("automation.change-no-longer-applies", "content/automation/change-no-longer-applies.md")
)

func onNextLine(node Node) Node { return Join("\n", Compose(), node) }

func delegatedBrief(body Node) Node {
	return Compose(Trim(body), When(Present(seedID), seedContract))
}

func leafOpening(body Node) Node {
	return Use("delegation.opening", "content/delegation/opening.md",
		Bind("identity", leafIdentity), Bind("brief", Trim(body)))
}

func routineChange(whenReverted, whenChanged Node) Node {
	return Join("",
		Choose(Enabled(reverted), whenReverted, whenChanged),
		When(Present(linesRemoved), onNextLine(changeRemoved)),
		When(Present(linesAdded), onNextLine(changeAdded)),
		When(Enabled(somethingRemoved), onNextLine(changeNoLongerApplies)))
}

func originRecipients() []Recipient {
	return []Recipient{
		{ID: "delegation", Description: "Visible delegated session; appended after launch instructions.", Events: []Event{
			On("handover", "opening_message", "Existing seed assigned to a new agent.", leafOpening(seedContract)),
			On("handover-brief", "message_fragment", "Seed reference for a handover opening.", seedContract),
			On("opening", "opening_message", "Delegation identity and seed reference.", leafOpening(seedContract)),
			On("brief", "message_fragment", "Seed reference for the delegated opening, under who the delegate works for when it is a bot's worker.", Compose(workerIdentity, seedContract)),
			On("started", "cli_output", "attn delegate, after the agent started.", Use("delegation.started", "content/delegation/started.md")),
			On("failed", "inbox_content", "A delegation the session started failed after attn accepted it and before it had a seed; a notice to that session.", Use("delegation.failed", "content/delegation/failed.md", Bind("request_id", Input(requestID)), Bind("failure", Input(failure)))),
			On("failed-note", "seed_note", "A delegation failed after attn accepted it; a ringing note on its seed, which reaches the dispatcher through the seed's watch and its plot.", Use("delegation.failed-note", "content/delegation/failed-note.md", Bind("request_id", Input(requestID)), Bind("failure", Input(failure)), Bind("redelegate", Input(redelegate)))),
			On("worker-closed", "inbox_content", "The user closed a bot's worker whose seed is not finished; a notice to the chat that started it.", Use("delegation.worker-closed", "content/bots/worker-closed.md", Bind("name", Input(workerName)), Bind("seed_id", Input(seedID)))),
			On("worker-closed-to-worker", "inbox_content", "The user closed a bot's worker whose seed is not finished; a notice to the worker that created it.", Use("delegation.worker-closed-to-worker", "content/bot-workers/worker-closed.md", Bind("name", Input(workerName)), Bind("seed_id", Input(seedID)))),
			On("authorization", "message_fragment", "The seed's authorization, after the role block of a delegation or handover opening.", authorizationLine),
			On("identity", "message_fragment", "Delegation identity shared by delegation and automation.", leafOpening(Input(brief))),
			On("authorization-update", "inbox_content", "A change to a seed's authorization by someone other than its tender, typed into the tender's conversation as the user's message.", authorizationUpdate),
			On("authorization-cleared", "inbox_content", "The removal of a seed's authorization by someone other than its tender, typed into the tender's conversation as the user's message.", authorizationCleared),
		}},
		{ID: "automation", Description: "Scheduled or event-triggered visible session.", Events: []Event{
			On("opening", "opening_message", "Configured task, local-review restriction, stake, closing when an automations-queue run has nothing for the user, and occurrence input.",
				leafOpening(Join("",
					Compose(
						delegatedBrief(Join("", Input(brief), When(Enabled(localReview), Use("automation.local-review", "content/automation/local-review.md")))),
						When(Enabled(automationsQueue), closeWhenDone(Use("automation.end-turn", "content/automation/end-turn.md")))),
					Choose(Enabled(hasTarget),
						Join("\n\n---\n\n", Compose(), automationTarget),
						occurrenceData),
				))),
			On("occurrence-note", "seed_note", "A later occurrence delivered into a session an earlier run opened, noted on its seed: the run, the occurrence input, and the queue guidance for the automation's join_queue at delivery, which replaces what earlier occurrences said.",
				Join("\n\n", Use("automation.occurrence-note", "content/automation/occurrence-note.md", Bind("run_id", Input(runID)), Bind("input_path", Input(inputPath))),
					Choose(Enabled(automationsQueue), closeWhenDone(openTurn), inQueue))),
			On("member-message", "inbox_content", "A run of an automation addressed to a crew member, saved in the member's mailbox: names the automation, carries its configured message, then the untrusted-data contract.",
				Join("", Use("automation.member-message", "content/automation/member-message.md", Bind("definition", Quoted(automationName)), Bind("brief", Input(brief))), occurrenceData)),
			On("routine-run", "user_message", "A run of a bot's routine, as attn's prompt in its routine chat: what the run may do and how it reports, the newest part of the bot chat, then the routine's prompt.",
				Compose(
					Use("automation.routine-run", "content/automation/routine-run.md", Bind("name", Quoted(automationName)), Bind("due", Input(TextField("due", "When the run was due, on the home's clock, such as Mon, Dec 21, 2026 08:30 CET.")))),
					When(Present(newestTalk), Use("automation.routine-run-newest", "content/automation/routine-run-newest.md", Bind("newest", Input(newestTalk)))),
					Use("automation.routine-run-prompt", "content/automation/routine-run-prompt.md", Bind("prompt", Input(brief))))),
			On("routine-changed", "message_fragment", "What others changed in a routine since its last run, placed among the messages in the prompt of its next run.",
				routineChange(
					Use("automation.routine-reverted", "content/automation/routine-reverted.md"),
					Use("automation.routine-changed", "content/automation/routine-changed.md"))),
			On("routine-note", "message_fragment", "In front of the next prompt of a bot's chat, after someone other than the bot changed one of its routines.",
				Use("automation.routine-note", "content/automation/routine-note.md", Bind("text", routineChange(
					Use("automation.bot-routine-reverted", "content/automation/bot-routine-reverted.md", Bind("name", Quoted(automationName))),
					Use("automation.bot-routine-changed", "content/automation/bot-routine-changed.md", Bind("name", Quoted(automationName))))))),
			On("routine-result", "user_message", "What a run in a routine chat reported, handed to the bot in its bot chat as attn's note.",
				Use("automation.routine-result", "content/automation/routine-result.md",
					Bind("name", Quoted(automationName)),
					Bind("at", Input(TextField("at", "When the run was due, as a clock time on the home's clock."))),
					Bind("session", Input(TextField("session", "The routine chat's session id."))),
					Bind("report", Input(TextField("report", "The run's answer."))))),
			On("target", "message_fragment", "Authoritative pull request identity followed by the untrusted-data contract.", automationTarget),
		}},
		{ID: "bot-message", Description: "Bots that write to each other.", Events: []Event{
			On("message", "user_message", "What another bot wrote, handed to the bot in its bot chat as attn's note.",
				Use("bot-message.message", "content/bots/message.md",
					Bind("from", Quoted(TextField("from", "The name of the bot that wrote."))),
					Bind("message", Input(TextField("message", "The message's id."))),
					Bind("answer", Input(TextField("answer", "Whether the writer waits for an answer: wanted, or not needed."))),
					Bind("text", Input(TextField("text", "The message."))))),
			On("not-started", "user_message", "That the other bot could not start for a message, handed to the bot that wrote it as attn's note.",
				Use("bot-message.not-started", "content/bots/message-not-started.md",
					Bind("bot", Quoted(TextField("bot", "The name of the bot that did not start."))),
					Bind("bot_name", Input(TextField("bot", "The name of the bot that did not start."))),
					Bind("message", Input(TextField("message", "The message's id."))),
					Bind("why", Input(TextField("why", "Why it did not start."))))),
		}},
		{ID: "session-instructions", Description: "Separate model answering questions about conversation evidence.", Events: []Event{
			On("question", "headless_prompt", "Labeled conversation and optional validation retry.",
				Use("session-instructions.question", "content/session-instructions/question.md",
					Bind("question", Input(TextField("question", "Question to answer."))),
					Bind("conversation", Input(TextField("conversation", "Labeled turns, including trailing newlines."))),
					Bind("retry", When(Enabled(FlagField("retry", "Retry after validation errors.")),
						template("session-instructions.retry", "content/session-instructions/retry.md", TextField("errors", "Validation errors separated by newline and dash.")))),
				)),
		}},
	}
}
