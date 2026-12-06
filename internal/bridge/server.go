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

	"golang.org/x/crypto/ssh"
)

const controlChannel = "attn-control"

type ServerConfig struct {
	HostKeyPath string
	Self        func() Identity
	Admit       func(Identity) *Refusal
	Logf        func(string, ...any)
	OnError     func(error)
	Handlers    Handlers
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

// ServeConn serves one bridge on raw, a connection this side dialed, until the bridge ends.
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
	sshConfig := &ssh.ServerConfig{NoClientAuth: true}
	for _, key := range keys.signers() {
		sshConfig.AddHostKey(key)
	}
	transport, channels, requests, err := ssh.NewServerConn(raw, sshConfig)
	if err != nil {
		return fmt.Errorf("bridge SSH authentication: %w", err)
	}
	defer transport.Wait()
	defer transport.Close()
	var drains sync.WaitGroup
	globalRequests := requests
	drains.Go(func() { ssh.DiscardRequests(globalRequests) })
	defer drains.Wait()
	defer transport.Close()
	var control ssh.Channel
	for incoming := range channels {
		if incoming.ChannelType() != controlChannel {
			_ = incoming.Reject(ssh.UnknownChannelType, "only attn-control is supported")
			continue
		}
		var channelRequests <-chan *ssh.Request
		control, channelRequests, err = incoming.Accept()
		if err != nil {
			return err
		}
		drains.Go(func() { ssh.DiscardRequests(channelRequests) })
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
	if err := json.NewEncoder(control).Encode(answer); err != nil {
		if answer.Refused != nil && answer.Refused.AfterSend != nil {
			answer.Refused.AfterSend()
		}
		return err
	}
	if answer.Refused != nil {
		_ = raw.SetDeadline(time.Now().Add(AnswerWithin))
		_, _ = io.Copy(io.Discard, control)
		if answer.Refused.AfterSend != nil {
			answer.Refused.AfterSend()
		}
		return answer.Refused
	}
	if err := raw.SetDeadline(time.Time{}); err != nil {
		return err
	}
	conn := newConn(ctx, transport, channels, cfg.Handlers, nil, control, decoder, home.Identity)
	onConn(conn)
	<-conn.Done()
	return nil
}
