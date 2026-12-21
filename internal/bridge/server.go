package bridge

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"sync"
	"time"
)

const controlChannel = "attn-control"

type ServerConfig struct {
	HostKeyPath  string
	Self         func() Identity
	Admit        func(Identity) *Refusal
	BeforeAnswer func(*Conn) (rollback func(error), err error)
	Logf         func(string, ...any)
	OnError      func(error)
	Handlers     Handlers
}

const (
	tlsHandshakeRecord = 0x16
	sshBannerFirstByte = 'S'
)

type prefixedConn struct {
	net.Conn
	prefix []byte
}

func (c *prefixedConn) Read(p []byte) (int, error) {
	if len(c.prefix) > 0 {
		n := copy(p, c.prefix)
		c.prefix = c.prefix[n:]
		return n, nil
	}
	return c.Conn.Read(p)
}

func Serve(ctx context.Context, listener net.Listener, cfg ServerConfig, onConn func(*Conn)) error {
	defer listener.Close()
	keys, err := hostKeys(cfg.HostKeyPath)
	if err != nil {
		return err
	}
	ctx, cancel := context.WithCancel(ctx)
	defer cancel()
	stopListener := context.AfterFunc(ctx, func() { _ = listener.Close() })
	defer stopListener()
	var handlers sync.WaitGroup
	defer handlers.Wait()
	for {
		raw, err := listener.Accept()
		if err != nil {
			cancel()
			if ctx.Err() != nil && errors.Is(err, net.ErrClosed) {
				return nil
			}
			return err
		}
		handlers.Go(func() {
			defer raw.Close()
			stop := context.AfterFunc(ctx, func() { _ = raw.Close() })
			defer stop()
			if err := serveConn(ctx, raw, keys, cfg, onConn); err != nil && ctx.Err() == nil && cfg.OnError != nil {
				cfg.OnError(err)
			}
		})
	}
}

func ServeConn(ctx context.Context, raw net.Conn, cfg ServerConfig, onConn func(*Conn)) error {
	defer raw.Close()
	keys, err := hostKeys(cfg.HostKeyPath)
	if err != nil {
		return err
	}
	stop := context.AfterFunc(ctx, func() { _ = raw.Close() })
	defer stop()
	return serveConn(ctx, raw, keys, cfg, onConn)
}

func serveConn(ctx context.Context, raw net.Conn, keys bridgeHostKeys, cfg ServerConfig, onConn func(*Conn)) error {
	if err := raw.SetDeadline(time.Now().Add(AnswerWithin)); err != nil {
		return err
	}
	var first [1]byte
	if _, err := io.ReadFull(raw, first[:]); err != nil {
		return fmt.Errorf("bridge transport handshake: %w", err)
	}
	peeked := &prefixedConn{Conn: raw, prefix: first[:]}
	var transport transport
	var err error
	switch first[0] {
	case tlsHandshakeRecord:
		transport, err = serveLinked(peeked, keys)
	case sshBannerFirstByte:
		transport, err = serveSSH(peeked, keys)
	default:
		return fmt.Errorf("bridge transport handshake: unexpected first byte 0x%02x", first[0])
	}
	if err != nil {
		return fmt.Errorf("bridge transport authentication: %w", err)
	}
	defer transport.Wait()
	defer transport.Close()
	var drains sync.WaitGroup
	defer drains.Wait()
	defer transport.Close()
	var control Channel
	for incoming := range transport.Incoming() {
		if incoming.ChannelType() != controlChannel {
			_ = incoming.Reject(UnknownChannelType, "only attn-control is supported")
			continue
		}
		var channelRequests <-chan *Request
		control, channelRequests, err = incoming.Accept()
		if err != nil {
			return err
		}
		drains.Go(func() { DiscardRequests(channelRequests) })
		break
	}
	if control == nil {
		return fmt.Errorf("bridge closed before control channel")
	}
	decoder := json.NewDecoder(control)
	var home hello
	if err := decoder.Decode(&home); err != nil {
		return fmt.Errorf("read home hello: %w", err)
	}
	if err := home.check(); err != nil {
		return err
	}
	if home.Refused != nil {
		home.Refused.Peer = &home.Identity
		return home.Refused
	}
	refused := instanceRefusal(home.Identity, cfg.Self())
	if refused == nil && cfg.Admit != nil {
		refused = cfg.Admit(home.Identity)
	}
	self := cfg.Self()
	if refused == nil {
		refused = buildRefusal(self, home.Identity)
	}
	answer := greeting(self)
	answer.HostKey = authorizedKey(keys.mldsa.PublicKey())
	answer.Refused = refused
	if answer.Refused != nil && answer.Refused.Peer == nil {
		answer.Refused.Peer = &home.Identity
	}
	if answer.Refused != nil {
		if err := json.NewEncoder(control).Encode(answer); err != nil {
			if answer.Refused.AfterSend != nil {
				answer.Refused.AfterSend()
			}
			return err
		}
		_ = raw.SetDeadline(time.Now().Add(AnswerWithin))
		_, _ = io.Copy(io.Discard, control)
		if answer.Refused.AfterSend != nil {
			answer.Refused.AfterSend()
		}
		return answer.Refused
	}
	conn := newConnPending(ctx, transport, home.Identity)
	stopConn := context.AfterFunc(conn.Context(), func() { _ = raw.Close() })
	defer stopConn()
	var rollback func(error)
	if cfg.BeforeAnswer != nil {
		rollback, err = cfg.BeforeAnswer(conn)
		if err != nil {
			conn.abort(err)
			return err
		}
	}
	if err := json.NewEncoder(control).Encode(answer); err != nil {
		conn.abort(err)
		if rollback != nil {
			rollback(err)
		}
		return err
	}
	if err := raw.SetDeadline(time.Time{}); err != nil {
		conn.abort(err)
		if rollback != nil {
			rollback(err)
		}
		return err
	}
	stopConn()
	conn.start(cfg.Handlers, nil, control, decoder)
	onConn(conn)
	<-conn.Done()
	return nil
}
