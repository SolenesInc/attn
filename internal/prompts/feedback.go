package prompts

func feedbackEvents() []Event {
	return []Event{
		On("quick-capture-file", "cli_output", "Retrieve one attachment: a file sent with a Quick Capture or an ask's answer.", template("session.quick-capture-file", "content/session/quick-capture-file.md", TextField("name", "Quoted file name"), TextField("media_type", "Media type"), TextField("bytes", "Byte count"), TextField("attachment_id", "Attachment ID"))),
		On("quick-capture-file-saved", "cli_output", "Inspect a downloaded attachment.", template("session.quick-capture-file-saved", "content/session/quick-capture-file-saved.md", TextField("path", "Saved file path"))),
		On("quick-capture", "user_message", "A Quick Capture the user sent: typed into the conversation by its ring, or printed by attn agent inbox when read first.", Use("session.quick-capture", "content/session/quick-capture-item.md",
			Bind("sent", Choose(Present(captureModule), template("session.quick-capture-from-module", "content/session/quick-capture-from-module.md", captureModule), Use("session.quick-capture-from-panel", "content/session/quick-capture-from-panel.md"))),
			Bind("message", Input(TextField("message", "User message"))), Bind("files", Input(TextField("files", "File retrieval instructions"))))),
		On("inbox-notification", "user_message", "Generic notification directing the recipient to the durable inbox.", toolsOr(Use("session.inbox-notification-tools", "content/session/inbox-notification-tools.md"), Use("session.inbox-notification", "content/session/inbox-notification.md"))),
		On("inbox-note", "user_message", "What the inbox rings into a bot chat in attn's own words, as a note.", template("session.inbox-note", "content/session/inbox-note.md", TextField("text", "The ring's own text."))),
		instructionsNoteEvent(),
		skillsNoteEvent(),
		On("memory-list", "message_fragment", "In front of the next prompt of a bot's chat or of a routine's run, when its conversation starts or was compacted and the bot remembers something.",
			Use("session.memory-list", "content/bots/memory-list.md", Bind("memory", Input(botMemory)))),
		On("memory-newest", "message_fragment", "In place of memory-list when the facts of the bot are too long to give whole. Holds those that changed last.",
			Use("session.memory-newest", "content/bots/memory-newest.md", Bind("memory", Input(botMemory)), Bind("shown", Input(botFactsShown)), Bind("total", Input(botFactsTotal)))),
		On("memory-note", "message_fragment", "In front of the next prompt of a bot's chat or of a routine's run, after a change of the bot's memory that this conversation did not make.",
			Use("session.memory-note", "content/bots/memory-note.md", Bind("memory", Input(botMemory)))),
		On("inbox-empty", "cli_output", "No unread items remain.", Use("session.inbox-empty", "content/session/inbox-empty.md")),
		On("inbox-more", "cli_output", "Read the next batch of unread items.", template("session.inbox-more", "content/session/inbox-more.md", TextField("remaining", "Unread items remaining."))),
		On("inbox-phone-silent", "cli_output", "After the items, when a notification started the reader's run, its stop still opens a turn, and phone access is on, so only the phone stays silent.", Use("session.inbox-phone-silent", "content/session/inbox-phone-silent.md")),
		On("inbox-quiet", "cli_output", "After the items, when a notification started the reader's run and quiet notifications keep its stop out of the queue.", Use("session.inbox-quiet", "content/session/inbox-quiet.md")),
		On("inbox-item", "cli_output", "An inbox item other than a peer message or maintenance prompt.", template("session.inbox-item", "content/session/inbox-item.md", TextField("content", "Rendered inbox item."))),
		On("tender-resume", "user_message", "Typed before the wake that resumed the closed session tending a waiting seed. Carries the wait's note and the ways to end the turn.", toolsOr(tenderResume("session.tender-resume-tools", "content/session/tender-resume-tools.md"), tenderResume("session.tender-resume", "content/session/tender-resume.md"))),
		On("wait-request", "user_message", "Typed into a session when the user picks Wait until… for it in the app. Asks the agent to set a wait with that deadline on the seed it tends.", toolsOr(template("session.wait-request-tools", "content/session/wait-request-tools.md", waitUntil), template("session.wait-request", "content/session/wait-request.md", waitUntil))),
		On("start-cause-message", "message_fragment", "inboxStartCause: an unread peer message that started the recipient's run. Names the sender, never the body.", template("session.start-cause-message", "content/session/start-cause-message.md", TextField("sender", "Sender name."))),
		On("start-cause-automation", "message_fragment", "inboxStartCause: an unread run of an automation addressed to the recipient that started its session. Names the automation, never its message.", Use("session.start-cause-automation", "content/session/start-cause-automation.md", Bind("definition", Quoted(TextField("definition", "Automation name."))))),
		On("start-cause-home-move", "message_fragment", "inboxStartCause: the unread message about a move of the home that started the Chief's session.", template("session.start-cause-home-move", "content/session/start-cause-home-move.md", TextField("to", "The machine the move took, or would have taken, the home to."))),
		On("start-cause-more", "message_fragment", "inboxStartCause: the unread items past the listing's tripwire.", template("session.start-cause-more", "content/session/start-cause-more.md", TextField("count", "Items not listed."))),
		On("peer-message", "cli_output", "Attributed peer message, including the trust boundary and reply command.",
			peerMessage("session.peer-message", "content/session/peer-message.md", peerReplyCLI)),
		On("peer-message-steer", "user_message", "A peer message sent with --steer, put into the recipient's running turn at its next step.",
			peerMessage("session.peer-message-steer", "content/session/peer-message-steer.md", peerReply)),
		On("peer-message-interrupt", "user_message", "A peer message sent with --interrupt: attn stopped the recipient's turn, and the message starts its next one.",
			peerMessage("session.peer-message-interrupt", "content/session/peer-message-interrupt.md", peerReply)),
	}
}

func skillsNoteEvent() Event {
	return On("skills-note", "message_fragment", "In front of the next prompt of a bot's chat or of a routine's run, after a skill of the bot changed.",
		Use("session.skills-note", "content/bots/skills-note.md", Bind("skills", botSkillList)))
}

func instructionsNoteEvent() Event {
	return On("instructions-note", "message_fragment", "In front of the next prompt of a bot's chat, after someone other than the bot changed the bot's instructions.",
		Use("session.instructions-note", "content/session/instructions-note.md", Bind("text",
			Choose(Enabled(FlagField("unlisted", "attn no longer keeps the version that the bot last read, so no lines can be named.")),
				Use("session.instructions-changed-unlisted", "content/session/instructions-changed-unlisted.md"),
				Compose(
					Choose(Enabled(reverted), Use("session.instructions-reverted", "content/session/instructions-reverted.md"), Use("session.instructions-changed", "content/session/instructions-changed.md")),
					When(Present(linesRemoved), changeRemoved),
					When(Present(linesAdded), changeAdded),
					When(Present(linesRemoved), changeNoLongerApplies))))))
}

var (
	captureModule  = TextField("module", "The title of the module whose screen the user sent it from; absent for every other capture.")
	waitUntil      = TextField("until", "The RFC3339 time the user picked.")
	peerReplyTo    = TextField("reply_to", "Reply target; absent when the sender is an MCP client, which takes no mail.")
	peerReplyCLI   = When(Present(peerReplyTo), template("session.peer-reply", "content/session/peer-reply.md", peerReplyTo))
	peerReply      = When(Present(peerReplyTo), toolsOr(template("session.peer-reply-tools", "content/session/peer-reply-tools.md", peerReplyTo), template("session.peer-reply", "content/session/peer-reply.md", peerReplyTo)))
	peerSenderKind = Choose(Present(peerReplyTo), Use("session.peer-sender-agent", "content/session/peer-sender-agent.md"), Use("session.peer-sender-client", "content/session/peer-sender-client.md"))
)

func peerMessage(id, source string, reply Node) Node {
	return Use(id, source, Bind("origin", Input(TextField("origin", "Sender identity."))), Bind("message", Input(TextField("message", "Literal peer message."))), Bind("sender_kind", peerSenderKind), Bind("reply", reply))
}

func tenderResume(id, source string) Node {
	return template(id, source, TextField("seed_id", "Seed id."), TextField("seed_title", "Seed title."), TextField("note", "The wait's note."))
}

func resourceRecipient() Recipient {
	return Recipient{ID: "authoring-agent", Description: "Agent-facing guidance loaded from CLI output.", Events: []Event{
		On("seed-guide", "cli_output", "attn seed guide: guidance for planning and reporting work.", Document("authoring.seed-guide", "content/resources/seed-guide.md")),
	}}
}

func annotationRecipients() []Recipient {
	return []Recipient{markdownAnnotationRecipient(), terminalAnnotationRecipient()}
}

func markdownAnnotationRecipient() Recipient {
	text := func(name string) Field { return TextField(name, name) }
	flag := func(name string) Condition { return Enabled(FlagField(name, name)) }
	fragment := func(name string, fields ...Field) Node {
		return Exact(template("annotation-markdown."+name, "content/annotations/markdown-"+name+".md", fields...))
	}
	position := Choose(flag("orphaned"), fragment("moved", text("start_line")),
		Choose(flag("multiline"), fragment("range", text("start_line"), text("end_line")),
			fragment("line", text("start_line"))))
	line := When(flag("has_anchor"), Join(" ", position, Compose()))
	quickLabel := Join("", fragment("quick-label", text("label"), text("quote")),
		When(flag("has_tip"), fragment("comment-line", text("tip"))))
	answer := Choose(flag("has_answer"), fragment("answer", text("answer")), fragment("unanswered"))
	place := Join("", Input(text("place")), When(flag("orphaned"), fragment("code-moved")))
	question := Choose(flag("has_file"),
		Use("annotation-markdown.code-question", "content/annotations/markdown-code-question.md",
			Bind("place", place), Bind("fence", Input(text("fence"))), Bind("quote", Input(text("quote"))), Bind("comment", Input(text("comment"))), Bind("answer", answer)),
		Use("annotation-markdown.question", "content/annotations/markdown-question.md",
			Bind("quote", Input(text("quote"))), Bind("comment", Input(text("comment"))), Bind("answer", answer)))
	comment := Choose(flag("quick_label"), quickLabel,
		Choose(flag("has_file"),
			Exact(Use("annotation-markdown.code-comment", "content/annotations/markdown-code-comment.md",
				Bind("place", place), Bind("fence", Input(text("fence"))), Bind("quote", Input(text("quote"))), Bind("comment", Input(text("comment"))))),
			fragment("comment", text("quote"), text("comment"))))
	edit := fragment("edit", text("place"), text("was_fence"), text("was"), text("now_fence"), text("now"))
	body := Choose(flag("deletion"), fragment("deletion", text("quote")),
		Choose(flag("global"), fragment("global", text("comment")),
			Choose(flag("edit"), edit,
				Choose(flag("question"), question, comment))))
	entry := Exact(Use("annotation-markdown.entry", "content/annotations/markdown-entry.md",
		Bind("index", Input(text("index"))), Bind("line", line), Bind("body", body)))
	seed := Use("annotation-markdown.seed", "content/annotations/markdown-seed.md",
		Bind("seed_id", Input(seedID)), Bind("title", When(flag("has_title"), fragment("title", text("title")))))
	file := Choose(Present(text("machine")), fragment("file-on", text("path"), text("machine")), fragment("file", text("path")))
	pieces := Choose(flag("singular"), fragment("piece"), fragment("pieces"))
	entries := Input(ProducedBy(text("entries"), "annotation-markdown/entry"))
	submit := Use("annotation-markdown.submit", "content/annotations/markdown-submit.md",
		Bind("subject", Choose(flag("seed"), seed, file)),
		Bind("count", Input(text("count"))),
		Bind("pieces", pieces),
		Bind("entries", entries),
		Bind("summary", When(Present(text("summary_rows")), fragment("summary", text("summary_rows")))))
	verdictText := func(name string, fields ...Field) Node {
		return template("annotation-markdown."+name, "content/annotations/markdown-"+name+".md", fields...)
	}
	verdict := Choose(flag("approve"), verdictText("verdict-approve"),
		Choose(flag("request_changes"), verdictText("verdict-request-changes", text("document")), verdictText("verdict-comment")))
	review := Use("annotation-markdown.review", "content/annotations/markdown-review.md",
		Bind("subject", file),
		Bind("marks", When(flag("has_marks"), Use("annotation-markdown.review-marks", "content/annotations/markdown-review-marks.md",
			Bind("count", Input(text("count"))), Bind("pieces", pieces), Bind("entries", entries)))),
		Bind("edits", When(flag("has_edits"), Use("annotation-markdown.review-edits", "content/annotations/markdown-review-edits.md",
			Bind("count", Input(text("edit_count"))),
			Bind("places", Choose(flag("edit_singular"), fragment("place"), fragment("places"))),
			Bind("entries", Input(ProducedBy(text("edit_entries"), "annotation-markdown/entry")))))),
		Bind("verdict", verdict))
	ask := Use("annotation-markdown.ask", "content/annotations/markdown-ask.md",
		Bind("subject", file),
		Bind("question", Choose(flag("has_file"),
			template("annotation-markdown.ask-code", "content/annotations/markdown-ask-code.md", text("place"), text("fence"), text("quote"), text("comment")),
			template("annotation-markdown.ask-prose", "content/annotations/markdown-ask-prose.md", text("quote"), text("comment")))),
		Bind("document", Input(text("document"))),
		Bind("id", Input(text("id"))))
	planMark := Exact(Use("annotation-markdown.plan-mark", "content/annotations/markdown-plan-mark.md",
		Bind("index", Input(text("index"))),
		Bind("kind", Choose(flag("remove"), fragment("plan-remove"),
			Choose(flag("question"), fragment("plan-question"), fragment("plan-change")))),
		Bind("id", Input(text("id"))),
		Bind("line", Input(text("line"))),
		Bind("fence", Input(text("fence"))),
		Bind("quote", Input(text("quote"))),
		Bind("words", When(Present(text("comment")), fragment("plan-words", text("comment"))))))
	plan := Use("annotation-markdown.plan", "content/annotations/markdown-plan.md",
		Bind("subject", Choose(flag("seed"), seed, file)),
		Bind("count", Input(text("count"))),
		Bind("places", Choose(flag("singular"), fragment("place"), fragment("places"))),
		Bind("entries", Input(ProducedBy(text("entries"), "annotation-markdown/plan-mark"))))
	return Recipient{ID: "annotation-markdown", Description: "Feedback sent from a Markdown document or seed to a session or seed log.", Events: []Event{
		On("submit", "user_message", "Sorted feedback entries and label counts are prepared by the adapter.", submit),
		On("review", "user_message", "A review the user sent from a review document: its marks in reading order, then the edits the user saved to the files, then the verdict, which may come alone.", review),
		On("question", "user_message", "A question the user asked on a review document, delivered at once. The agent answers it with attn review answer.", ask),
		On("entry", "message_fragment", "One annotation, including its place in the document or the code it marks, its kind, an answer to a question, an edit's text before and after, and optional quick-label guidance.", entry),
		On("plan", "user_message", "Every mark the user put on a plan on their phone, sent at once. The agent revises the plan and answers each with attn review reply.", plan),
		On("plan-mark", "message_fragment", "One mark on a plan: what the user wants, the paragraph as the Markdown has it, and the user's words, if any.", planMark),
	}}
}

func terminalAnnotationRecipient() Recipient {
	text := func(name string) Field { return TextField(name, name) }
	fragment := func(name string, fields ...Field) Node {
		return Exact(template("annotation-terminal."+name, "content/annotations/terminal-"+name+".md", fields...))
	}
	entry := Exact(Use("annotation-terminal.entry", "content/annotations/terminal-entry.md",
		Bind("index", Input(text("index"))),
		Bind("heading", Choose(Present(text("heading")), Input(text("heading")), fragment("comment-heading"))),
		Bind("quote", Input(text("quote"))),
		Bind("tip", When(Present(text("tip")), fragment("tip", text("tip")))),
		Bind("comment", When(Enabled(FlagField("has_comment", "The comment is nonempty.")), fragment("comment", text("comment"))))))
	submit := Use("annotation-terminal.submit", "content/annotations/terminal-submit.md",
		Bind("note", When(Present(text("note")), fragment("note", text("note")))),
		Bind("entries", Input(ProducedBy(text("entries"), "annotation-terminal/entry"))))
	return Recipient{ID: "annotation-terminal", Description: "Feedback sent from annotated terminal output.", Events: []Event{
		On("submit", "user_message", "Ordered entries and an optional overall note; the frontend trims trailing JavaScript whitespace.", submit),
		On("entry", "message_fragment", "One terminal selection; the adapter quotes lines and resolves a quick label.", entry),
	}}
}

func annotationLabelRecipient() Recipient {
	r := Recipient{ID: "annotation-label", Description: "Built-in quick-label instructions included with selected feedback."}
	for _, name := range []string{"verify-this", "show-the-receipt", "give-me-an-example", "consider-alternatives"} {
		r.Events = append(r.Events, On(name, "message_fragment", "Tip attached when this feedback label is selected.", Use("annotation-label."+name, "content/annotations/labels/"+name+".md")))
	}
	return r
}
