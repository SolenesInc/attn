package bridge

func UseLinkedTransport(dial *DialConfig) {
	if dial != nil {
		dial.linked = true
	}
}

type garbledCommand struct{}

func (garbledCommand) encode(_ *linkedTransport, in []byte) []byte {
	return append(in, 99)
}

func GarbleLinkedTransport(c *Conn) error {
	return c.transport.(*linkedTransport).send(garbledCommand{})
}
