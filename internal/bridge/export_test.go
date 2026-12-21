package bridge

type garbledCommand struct{}

func (garbledCommand) encode(_ *linkedTransport, in []byte) []byte {
	return append(in, 99)
}

func GarbleLinkedTransport(c *Conn) error {
	return c.transport.(*linkedTransport).send(garbledCommand{})
}
