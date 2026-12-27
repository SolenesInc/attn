package harness

type TerminalEvent interface{ terminalEvent() }

type Exited struct {
	Code              int
	Signal, Lifecycle string
}

type Dropped struct{}

type Handed struct{ Profile string }

type Working struct{ Session SessionID }

type Restarting struct{}

func (Exited) terminalEvent()     {}
func (Dropped) terminalEvent()    {}
func (Handed) terminalEvent()     {}
func (Working) terminalEvent()    {}
func (Restarting) terminalEvent() {}
