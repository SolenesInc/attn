package harness

type AgentTools struct {
	URL          string `json:"-"`
	Credential   string `json:"-"`
	Name         string `json:"name,omitempty"`
	Description  string `json:"description,omitempty"`
	Instructions string `json:"instructions,omitempty"`
}

// BotTold is how far a chat's agent has been told what others changed in its bot.
type BotTold struct {
	// Instructions is the version of the bot's instructions that the agent has, nil when attn knows of none.
	Instructions *int
	// RoutineChanges is the entry of the bot chat up to which the agent was told of changed routines, nil when attn knows
	// of none.
	RoutineChanges *int64
}
