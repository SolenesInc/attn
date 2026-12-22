package chat

func (c *Chat) InstructionsVersion() int { return c.h.host.Sessions().InstructionsVersion(c.id) }
