package bridge

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"

	"github.com/victorarias/attn/internal/stepclock"
	"golang.org/x/crypto/ssh"
)

type Pin struct {
	HostKey  string
	DaemonID string
}

func (p Pin) Fingerprint() string {
	key, _, _, _, err := ssh.ParseAuthorizedKey([]byte(p.HostKey))
	if err != nil {
		return ""
	}
	return ssh.FingerprintSHA256(key)
}

type DialConfig struct {
	Conn          net.Conn
	Pin           *Pin
	Self          Identity
	CheckHostKey  func(string) *Refusal
	Handlers      Handlers
	HandlersAfter <-chan struct{}
	Recognize     func(hostKey string) (Recognized, *Refusal)
	Claimed       string
	SSH           bool
	linked        bool
}

type Recognized struct {
	Pin       *Pin
	MachineID string
	Handlers  Handlers
}

func Dial(ctx context.Context, cfg DialConfig) (*Conn, *Pin, error) {
	handshakeCtx, cancel := context.WithCancelCause(ctx)
	deadline := stepclock.AfterFunc(AnswerTimer, AnswerWithin, func() { cancel(context.DeadlineExceeded) })
	defer deadline.Stop()
	defer cancel(context.Canceled)
	ready, seen, err := handshake(handshakeCtx, &cfg)
	var refusal *Refusal
	if err != nil && !errors.As(err, &refusal) && errors.Is(context.Cause(handshakeCtx), context.DeadlineExceeded) {
		err = fmt.Errorf("bridge to %s: no answer within %s: %w", cfg.Conn.RemoteAddr().String(), AnswerWithin, context.DeadlineExceeded)
	}
	if err != nil {
		return nil, seen, err
	}
	return newConn(ctx, ready.transport, cfg.Handlers, cfg.HandlersAfter, ready.control, ready.decoder, ready.peer), seen, nil
}

type authenticatedPeer struct {
	transport transport
	control   Channel
	decoder   *json.Decoder
	peer      Identity
}

func handshake(handshakeCtx context.Context, cfg *DialConfig) (*authenticatedPeer, *Pin, error) {
	raw := cfg.Conn
	success := false
	defer func() {
		if !success {
			_ = raw.Close()
		}
	}()
	stopRaw := context.AfterFunc(handshakeCtx, func() { _ = raw.Close() })
	defer stopRaw()
	seen := &Pin{}
	var pinErr, unrecognized *Refusal
	pinned := cfg.Claimed
	if cfg.Pin != nil {
		pinned = cfg.Pin.HostKey
	}
	checkHostKey := func(hostKey string) error {
		seen.HostKey = hostKey
		if cfg.Recognize != nil {
			var recognized Recognized
			if recognized, unrecognized = cfg.Recognize(seen.HostKey); unrecognized == nil {
				cfg.Pin, cfg.Self.PeerMachineID, cfg.Handlers = recognized.Pin, recognized.MachineID, recognized.Handlers
			}
			return nil
		}
		if cfg.Pin == nil && cfg.CheckHostKey != nil {
			if pinErr = cfg.CheckHostKey(seen.HostKey); pinErr != nil {
				return pinErr
			}
		}
		if cfg.Pin != nil && seen.HostKey != cfg.Pin.HostKey {
			pinErr = &Refusal{Reason: "identity", Detail: fmt.Sprintf("outpost %s (%s) changed host key: pinned %s, received %s; if you expect that, re-pair it in Settings → Machines", cfg.Pin.DaemonID, cfg.Conn.RemoteAddr().String(), cfg.Pin.Fingerprint(), seen.Fingerprint())}
			return pinErr
		}
		return nil
	}
	var transport transport
	var err error
	if cfg.linked && !cfg.SSH {
		transport, err = dialLinked(raw, pinned, checkHostKey)
	} else {
		transport, err = dialSSH(raw, pinned, checkHostKey)
	}
	if err != nil {
		if pinErr != nil {
			return nil, seen, pinErr
		}
		if errors.Is(err, errPeerSpeaksSSH) {
			return nil, nil, &Refusal{
				Reason: "build",
				Detail: fmt.Sprintf("outpost at %s runs an older build; choose Update in Settings → Machines at the home", cfg.Conn.RemoteAddr().String()),
			}
		}
		return nil, seen, err
	}
	closeTransport := func() {
		_ = transport.Close()
		transport.Wait()
	}
	defer func() {
		if !success {
			closeTransport()
		}
	}()
	var control Channel
	var channelRequests <-chan *Request
	if early, ok := transport.(*linkedTransport); ok {
		control, channelRequests, err = early.openEarly(controlChannel, nil)
	} else {
		control, channelRequests, err = openChannel(handshakeCtx, transport, controlChannel, nil)
	}
	if err != nil {
		return nil, seen, err
	}
	go DiscardRequests(channelRequests)
	greeting := greeting(cfg.Self)
	greeting.Refused = unrecognized
	if err := json.NewEncoder(control).Encode(greeting); err != nil {
		return nil, seen, err
	}
	if unrecognized != nil {
		return nil, seen, unrecognized
	}
	decoder := json.NewDecoder(control)
	var answer hello
	err = decoder.Decode(&answer)
	if errors.Is(err, io.EOF) {
		err = fmt.Errorf("outpost at %s closed before its bridge hello; if it runs an older build, choose Update in Settings → Machines at the home: %w", cfg.Conn.RemoteAddr().String(), err)
	}
	if err == nil {
		err = answer.check()
	}
	if err == nil {
		seen.DaemonID = answer.DaemonID
		if handedOver, ok := handedOverKey(seen.HostKey, answer.HostKey); ok {
			seen.HostKey = handedOver
		}
		if cfg.Pin != nil && cfg.Pin.DaemonID != seen.DaemonID {
			err = &Refusal{Reason: "identity", Detail: fmt.Sprintf("outpost at %s changed daemon id: pinned %s, received %s; if you expect that, re-pair it in Settings → Machines", cfg.Conn.RemoteAddr().String(), cfg.Pin.DaemonID, seen.DaemonID)}
		} else if answer.Refused != nil {
			answer.Refused.Peer = &answer.Identity
			err = answer.Refused
		} else if refusal := instanceRefusal(cfg.Self, answer.Identity); refusal != nil {
			err = refusal
		} else if refusal := buildRefusal(cfg.Self, answer.Identity); refusal != nil {
			err = refusal
		}
	}
	if err != nil {
		return nil, seen, err
	}
	if handshakeCtx.Err() != nil {
		return nil, seen, handshakeCtx.Err()
	}
	if !stopRaw() && handshakeCtx.Err() != nil {
		return nil, seen, handshakeCtx.Err()
	}
	success = true
	return &authenticatedPeer{transport: transport, control: control, decoder: decoder, peer: answer.Identity}, seen, nil
}
