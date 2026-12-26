package prompts

func surfaceRecipient() Recipient {
	text := func(name, description string) Field { return TextField(name, description) }
	sent := Use("surface.answers-sent", "content/surface/answers-sent.md",
		Bind("sender", Input(text("sender", "The user, or the agent whose press submitted it, such as Agent Fix the build."))),
		Bind("title", Input(text("title", "Quoted surface title, or its surface id."))),
		Bind("surface", Input(text("surface", "The surface id, such as sf-7k3f9m."))),
		Bind("summary", Input(text("summary", "The submitted values and item verdicts, formatted for the agent."))))
	return Recipient{ID: "surface", Description: "Session surfaces: trees of UI nodes an agent opens for one task, and the answers submitted back.", Events: []Event{
		On("answers-sent", "inbox_content", "The user, or an agent's press, submitted a form or steps surface owned by a session, typed into the session's inbox.", sent),
	}}
}
