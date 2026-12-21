package bridge

import "net"

type transport interface {
	OpenChannel(kind string, payload []byte) (Channel, <-chan *Request, error)
	Incoming() <-chan NewChannel
	LocalAddr() net.Addr
	RemoteAddr() net.Addr
	Close() error
	Wait()
}

type openRejected struct {
	Code    RejectReason
	Message string
}

func (e *openRejected) Error() string {
	return "bridge channel open rejected: " + e.Message
}
