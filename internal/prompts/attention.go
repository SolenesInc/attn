package prompts

type attentionOption struct{ flag, source string }

var attentionVerdicts = []attentionOption{
	{"open", "content/attention/verdict-open.md"},
	{"quiet", "content/attention/verdict-quiet.md"},
	{"finished", "content/attention/verdict-finished.md"},
}

var attentionLabels = []attentionOption{
	{"unread_report", "content/attention/label-unread-report.md"},
	{"asks_you", "content/attention/label-asks-you.md"},
	{"nothing_wakes_it", "content/attention/label-nothing-wakes-it.md"},
	{"stuck_wait", "content/attention/label-stuck-wait.md"},
}

func (o attentionOption) text() Node {
	return Use("attention.option-"+o.flag, o.source)
}

func supervisorEvent() Event {
	bindings := []Binding{Bind("facts", Input(TextField("facts", "The agent's facts as JSON.")))}
	for _, o := range attentionLabels {
		bindings = append(bindings, Bind(o.flag, o.text()))
	}
	return On("supervisor", "headless_prompt", "rust/attnd/monitor/src/attention/decider.rs", Use("attention.supervisor", "content/attention/supervisor.md", bindings...))
}

func typeSafeVerdictEvent() Event {
	return On("typesafe-verdict", "decision_question", "rust/attnd/monitor/src/attention/decider.rs: the instructions of the verdict question TypeSafe answers, with the facts as its state.",
		Use("attention.typesafe-verdict", "content/attention/typesafe-verdict.md"))
}

func typeSafeLabelEvent() Event {
	return On("typesafe-label", "decision_question", "rust/attnd/monitor/src/attention/decider.rs: the instructions of the label question TypeSafe answers, read for an OPEN verdict.",
		Use("attention.typesafe-label", "content/attention/typesafe-label.md"))
}

func attentionOptionEvent() Event {
	var options []Node
	for _, o := range append(append([]attentionOption{}, attentionVerdicts...), attentionLabels...) {
		options = append(options, When(Enabled(FlagField(o.flag, "Render the "+o.flag+" option.")), o.text()))
	}
	return On("option", "decision_question", "rust/attnd/monitor/src/attention/decider.rs: one verdict's or label's description, a criterion TypeSafe reads and the reason of the verdict it gives.",
		Compose(options...))
}

func waitCheckEvent() Event {
	answer := TextField("answer", "The agent's answer to the previous check of this wait, when it answered one.")
	return On("wait-check", "inbox_content", "A supervisor notice to an agent whose background wait passed an elapsed checkpoint.",
		Use("attention.wait-check", "content/attention/wait-check.md",
			Bind("wait", Input(TextField("wait", "The wait: task and its quoted description and id, or wait when the harness listed no task."))),
			Bind("age", Input(TextField("age", "How long the wait has run, such as 20 min or 4 h."))),
			Bind("silent", Input(TextField("silent", "How long since the agent's last model request."))),
			Bind("ask", Compose(
				When(Present(answer), Use("attention.wait-check-answered", "content/attention/wait-check-answered.md", Bind("answer", Quoted(answer)))),
				Choose(Enabled(FlagField("last", "The 4 h check, attn's last of this wait.")),
					Use("attention.wait-check-last", "content/attention/wait-check-last.md"),
					Use("attention.wait-check-ask", "content/attention/wait-check-ask.md"))))))
}

var finishedReason = TextField("reason", "The verdict's reason.")

func finishedCheckEvent() Event {
	return On("finished-check", "inbox_content", "A supervisor notice to an agent the supervisor judged finished, before attn marks it finished.",
		toolsOr(
			Use("attention.finished-check-tools", "content/attention/finished-check-tools.md", Bind("reason", Input(finishedReason))),
			Use("attention.finished-check", "content/attention/finished-check.md", Bind("reason", Input(finishedReason)))))
}

func delegateCheckEvent() Event {
	return On("delegate-check", "inbox_content", "A supervisor notice to a live dispatcher whose delegate the supervisor judged open or finished, before attn opens the delegate's turn or marks it finished.",
		Compose(Use("attention.delegate-check", "content/attention/delegate-check.md",
			Bind("delegate", Input(TextField("delegate", "The delegate's name."))),
			Bind("session", Input(TextField("session", "The delegate's short session id."))),
			Bind("reason", Input(TextField("reason", "The verdict's reason."))),
			Bind("verdict", Choose(Enabled(FlagField("finished", "The verdict is finished; otherwise open.")),
				Use("attention.delegate-finished", "content/attention/delegate-finished.md"),
				Use("attention.delegate-open", "content/attention/delegate-open.md")))),
			When(Enabled(FlagField("user_next", "Unanswered, the delegate goes to the user. Not set for a bot's worker, which never does.")),
				Use("attention.delegate-check-deadline", "content/attention/delegate-check-deadline.md",
					Bind("unanswered", Choose(Enabled(FlagField("finished", "The verdict is finished; otherwise open.")),
						Use("attention.delegate-unanswered-finished", "content/attention/delegate-unanswered-finished.md"),
						Use("attention.delegate-unanswered-open", "content/attention/delegate-unanswered-open.md")))))))
}
