package chat

func (c *Chat) Shows() string { return c.h.host.Sessions().BotChatShows(c.id) }

func (c *Chat) InstructionsVersion(shows string) int {
	return c.h.host.Sessions().InstructionsVersion(c.id, shows)
}
