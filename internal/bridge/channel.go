package bridge

import "io"

type Channel interface {
	io.ReadWriteCloser
	CloseWrite() error
	SendRequest(name string, wantReply bool, payload []byte) (bool, error)
}

type NewChannel interface {
	ChannelType() string
	ExtraData() []byte
	Accept() (Channel, <-chan *Request, error)
	Reject(reason RejectReason, message string) error
}

type RejectReason uint8

const (
	Prohibited RejectReason = iota + 1
	ResourceShortage
	UnknownChannelType
	ConnectionFailed
)

type Request struct {
	Type      string
	WantReply bool
	Payload   []byte
	reply     func(ok bool) error
}

func (r *Request) Reply(ok bool) error {
	if !r.WantReply {
		return nil
	}
	return r.reply(ok)
}

func DiscardRequests(requests <-chan *Request) {
	for request := range requests {
		_ = request.Reply(false)
	}
}
