package prompts

func surfaceRecipient() Recipient {
	text := func(name, description string) Field { return TextField(name, description) }
	sent := Use("surface.answers-sent", "content/surface/answers-sent.md",
		Bind("title", Input(text("title", "Quoted surface title, or its surface id."))),
		Bind("surface", Input(text("surface", "The surface id, such as sf-7k3f9m."))),
		Bind("summary", Input(text("summary", "The values and item verdicts the user submitted, formatted for the agent."))))
	byAgent := Use("surface.answers-sent-by-agent", "content/surface/answers-sent-by-agent.md",
		Bind("agent", Input(text("agent", "The agent whose press submitted it, such as Agent Fix the build, or An agent when attn does not know which."))),
		Bind("title", Input(text("title", "Quoted surface title, or its surface id."))),
		Bind("surface", Input(text("surface", "The surface id, such as sf-7k3f9m."))),
		Bind("summary", Input(text("summary", "The values and item verdicts the agent submitted, formatted for the agent that opened the surface."))))
	return Recipient{ID: "surface", Description: "Session surfaces: trees of UI nodes an agent opens for one task, and the answers the user submits back.", Events: []Event{
		On("answers-sent", "inbox_content", "The user submitted a form or steps surface owned by a session, typed into the session's inbox.", sent),
		On("answers-sent-by-agent", "inbox_content", "An agent's press submitted a form or steps surface owned by a session. It waits in the session's inbox and does not count as the user's words.", byAgent),
	}}
}
