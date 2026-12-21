package prompts

func surfaceRecipient() Recipient {
	text := func(name, description string) Field { return TextField(name, description) }
	sent := Use("surface.answers-sent", "content/surface/answers-sent.md",
		Bind("title", Input(text("title", "Quoted surface title, or its surface id."))),
		Bind("surface", Input(text("surface", "The surface id, such as sf-7k3f9m."))),
		Bind("summary", Input(text("summary", "The values and item verdicts the user submitted, formatted for the agent."))))
	return Recipient{ID: "surface", Description: "Session surfaces: trees of UI nodes an agent opens for one task, and the answers the user submits back.", Events: []Event{
		On("answers-sent", "inbox_content", "The user submitted a form or steps surface owned by a session, typed into the session's inbox.", sent),
	}}
}
