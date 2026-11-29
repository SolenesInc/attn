package prompts

func lifecycleRecipients() []Recipient {
	return []Recipient{
		crewRecipient(),
		{ID: "chief",
			Description: "Chief",
			Events:      []Event{On("seed-assignment", "user_message", "User assigned a seed to the chief to choose its working context.", template("chief.seed-assignment", "content/chief/seed-assignment.md", seedID))}},

		{ID: "home",
			Description: "The agent attn home fix hands the home's missing paths to.",
			Events: []Event{
				On("fix-seed", "seed_body", "The body of the seed attn home fix plants from the fix list.",
					template("home.fix-seed", "content/home/fix-seed.md",
						TextField("machine", "The home's machine."),
						TextField("paths", "The fix list, one entry per path with what breaks and the command that changes it."))),
				On("fix-assigned", "cli_output", "attn home fix --crew gave the fix seed to a crew member; a note on the seed that rings the member, which reads it in attn seed show.",
					template("home.fix-assigned", "content/home/fix-assigned.md", seedID)),
			}},

		{ID: "turn-classifier",
			Description: "Separate model deciding whether a turn needs user input.",
			Events: []Event{
				On("classify", "headless_prompt", "internal/classifier.BuildPrompt",
					template("turn-classifier.classify", "content/turn-classifier/classify.md",
						TextField("message", "Message"))),
			}},

		{ID: "attention",
			Description: "Separate model deciding whether a stopped or waiting agent's turn should open to the user.",
			Events: []Event{supervisorEvent(),
				typeSafeVerdictEvent(),
				typeSafeLabelEvent(),
				attentionOptionEvent(),
				waitCheckEvent(),
				finishedCheckEvent(),
				delegateCheckEvent()}},

		{ID: "terminal",
			Description: "A terminal an agent opened with a command.",
			Events: []Event{On("command-not-typed", "inbox_content", "terminal_open called as a tool answered before its command was typed, and typing it failed; a notice to the session that opened the terminal.",
				template("terminal.command-not-typed", "content/terminal/command-not-typed.md",
					TextField("terminal", "The opened terminal's id."),
					TextField("failure", "Why the command was not typed."))),
				On("command-may-have-run", "inbox_content", "terminal_open called as a tool answered before its command was typed, and the daemon restarted after it began typing the command; a notice to the session that opened the terminal.",
					template("terminal.command-may-have-run", "content/terminal/command-may-have-run.md",
						TextField("terminal", "The opened terminal's id."),
						TextField("command", "The command attn was typing.")))}},

		{ID: "session-title",
			Description: "Session title",
			Events: []Event{On("instructions", "system_prompt", "Title generation instructions.", Use("session-title.instructions", "content/session-title/instructions.md")), On("generate", "user_message", "internal/daemon/session_title.go: execSessionTitleHeadless",
				template("session-title.generate", "content/session-title/generate.md",
					TextField("conversation", "Conversation")))}},
	}
}
