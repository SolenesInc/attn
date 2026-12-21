package bridge

import (
	"errors"
	"net"
	"sync"

	"golang.org/x/crypto/ssh"
)

type sshTransport struct {
	conn     ssh.Conn
	incoming chan NewChannel
	closed   chan struct{}
	closing  sync.Once
	drains   sync.WaitGroup
}

func newSSHTransport(conn ssh.Conn, channels <-chan ssh.NewChannel, globalRequests <-chan *ssh.Request) *sshTransport {
	t := &sshTransport{conn: conn, incoming: make(chan NewChannel), closed: make(chan struct{})}
	t.drains.Go(func() { ssh.DiscardRequests(globalRequests) })
	t.drains.Go(func() {
		defer close(t.incoming)
		for channel := range channels {
			select {
			case t.incoming <- sshNewChannel{NewChannel: channel, transport: t}:
			case <-t.closed:
			}
		}
	})
	return t
}

func dialSSH(raw net.Conn, pinned string, checkHostKey func(hostKey string) error) (*sshTransport, error) {
	config := &ssh.ClientConfig{User: "attn", HostKeyAlgorithms: hostKeyAlgorithms(pinned), HostKeyCallback: func(_ string, _ net.Addr, key ssh.PublicKey) error {
		return checkHostKey(authorizedKey(key))
	}}
	conn, channels, requests, err := ssh.NewClientConn(raw, raw.RemoteAddr().String(), config)
	if err != nil {
		return nil, err
	}
	return newSSHTransport(conn, channels, requests), nil
}

func serveSSH(raw net.Conn, keys bridgeHostKeys) (*sshTransport, error) {
	config := &ssh.ServerConfig{NoClientAuth: true}
	for _, key := range keys.signers() {
		config.AddHostKey(key)
	}
	conn, channels, requests, err := ssh.NewServerConn(raw, config)
	if err != nil {
		return nil, err
	}
	return newSSHTransport(conn, channels, requests), nil
}

func (t *sshTransport) OpenChannel(kind string, payload []byte) (Channel, <-chan *Request, error) {
	channel, requests, err := t.conn.OpenChannel(kind, payload)
	var rejected *ssh.OpenChannelError
	if errors.As(err, &rejected) {
		return nil, nil, &openRejected{Code: rejectReasonFromSSH(rejected.Reason), Message: rejected.Message}
	}
	if err != nil {
		return nil, nil, err
	}
	return channel, t.requests(requests), nil
}

func (t *sshTransport) Incoming() <-chan NewChannel { return t.incoming }
func (t *sshTransport) LocalAddr() net.Addr         { return t.conn.LocalAddr() }
func (t *sshTransport) RemoteAddr() net.Addr        { return t.conn.RemoteAddr() }

func (t *sshTransport) Close() error {
	t.closing.Do(func() { close(t.closed) })
	return t.conn.Close()
}

func (t *sshTransport) Wait() {
	_ = t.conn.Wait()
	t.drains.Wait()
}

func (t *sshTransport) requests(requests <-chan *ssh.Request) <-chan *Request {
	out := make(chan *Request)
	go func() {
		defer close(out)
		for request := range requests {
			converted := &Request{Type: request.Type, WantReply: request.WantReply, Payload: request.Payload, reply: func(ok bool) error { return request.Reply(ok, nil) }}
			select {
			case out <- converted:
			case <-t.closed:
				_ = converted.Reply(false)
			}
		}
	}()
	return out
}

type sshNewChannel struct {
	ssh.NewChannel
	transport *sshTransport
}

func (c sshNewChannel) Accept() (Channel, <-chan *Request, error) {
	channel, requests, err := c.NewChannel.Accept()
	if err != nil {
		return nil, nil, err
	}
	return channel, c.transport.requests(requests), nil
}

func (c sshNewChannel) Reject(reason RejectReason, message string) error {
	return c.NewChannel.Reject(sshRejectReason(reason), message)
}

func sshRejectReason(reason RejectReason) ssh.RejectionReason {
	switch reason {
	case ResourceShortage:
		return ssh.ResourceShortage
	case UnknownChannelType:
		return ssh.UnknownChannelType
	case ConnectionFailed:
		return ssh.ConnectionFailed
	default:
		return ssh.Prohibited
	}
}

func rejectReasonFromSSH(reason ssh.RejectionReason) RejectReason {
	switch reason {
	case ssh.ResourceShortage:
		return ResourceShortage
	case ssh.UnknownChannelType:
		return UnknownChannelType
	case ssh.ConnectionFailed:
		return ConnectionFailed
	default:
		return Prohibited
	}
}
