package daemon

import (
	"context"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/enrollment"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/brout/decision"
	"github.com/victorarias/brout/provider"
	"github.com/victorarias/brout/provider/systemone"
	"github.com/victorarias/brout/router"
	"github.com/victorarias/brout/server"
	"golang.org/x/crypto/ssh"
)

const (
	// The slowest of 1,076 TypeSafe calls in the stop-classifier eval took 1.10 s (F4 on s-8jexwq).
	broutTimeout                     = 5 * time.Second
	BroutAttemptTimer stepclock.Name = "brout_attempt"
	broutRoute                       = "typesafe/jev-latest"
	broutListenOff                   = "off"
)

type broutRouter struct {
	mu       sync.Mutex
	current  *router.Router
	building bool
	stale    bool
}

func (b *broutRouter) router() *router.Router {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.current
}

func (d *Daemon) buildBroutRouter(keyChanged bool) {
	b := &d.brout
	b.mu.Lock()
	if b.building {
		b.stale = b.stale || keyChanged
		b.mu.Unlock()
		return
	}
	b.building = true
	b.mu.Unlock()
	release := d.clock.Hold()
	built := d.life.Go("broutRouter", func() {
		defer release()
		for {
			r := d.readBroutRouter()
			b.mu.Lock()
			if b.stale {
				b.stale = false
				b.mu.Unlock()
				continue
			}
			b.current, b.building = r, false
			b.mu.Unlock()
			d.configureBroutEndpoint()
			return
		}
	})
	if !built {
		release()
		b.mu.Lock()
		b.building = false
		b.mu.Unlock()
	}
}

func (d *Daemon) readBroutRouter() *router.Router {
	if !d.enrollmentStatus().IsHome() {
		return nil
	}
	key, err := d.store.Secret(setting.BroutTypeSafeKey.Key)
	if err != nil {
		d.logf("brout: read the TypeSafe key: %v", err)
		return nil
	}
	if key == "" {
		return nil
	}
	return d.newBroutRouter(key)
}

func (d *Daemon) newBroutRouter(key string) *router.Router {
	spec := systemone.TypeSafe
	if url := config.TypeSafeURL(); url != "" {
		spec.BaseURL = url
	}
	typesafe := systemone.New("typesafe", spec, http.Header{"Authorization": {"Bearer " + key}}, &http.Client{})
	return router.New(map[string]provider.Provider{"typesafe": typesafe}, []string{broutRoute}, broutTimeout, broutClock{d.clock})
}

type broutClock struct{ clock *stepclock.Clock }

func (c broutClock) Now() time.Time { return c.clock.Now() }

func (c broutClock) AfterFunc(d time.Duration, f func()) func() bool {
	return c.clock.AfterFunc(BroutAttemptTimer, d, f).Stop
}

var typeSafeKeyProbe = decision.Request{
	State: []byte(`"attn checks a TypeSafe key."`),
	Questions: map[string]decision.Question{"check": {Type: decision.Choice, Instructions: []byte(`"Does the text mention a key?"`),
		Choices: []decision.Option{{Name: "yes"}, {Name: "no"}}}},
}

func (d *Daemon) validateTypeSafeKey(key string) error {
	if key == "" {
		return nil
	}
	_, attempts, err := d.newBroutRouter(key).Decide(d.life.Context(), typeSafeKeyProbe)
	if err == nil {
		return nil
	}
	if failure, ok := errors.AsType[*decision.Error](err); ok && failure.Type == "unavailable" && lastAttempt(attempts).Status == 0 {
		return fmt.Errorf("TypeSafe did not answer: %v", broutError(err, attempts))
	}
	return fmt.Errorf("TypeSafe refused the key: %v", broutError(err, attempts))
}

func broutError(err error, attempts []router.Attempt) error {
	if last := lastAttempt(attempts); last.Error != "" {
		return errors.New(last.Error)
	}
	return err
}

func lastAttempt(attempts []router.Attempt) router.Attempt {
	if len(attempts) == 0 {
		return router.Attempt{}
	}
	return attempts[len(attempts)-1]
}

const bridgeBrout = "brout"

type broutEndpoint struct {
	configuring sync.Mutex
	mu          sync.Mutex
	listener    net.Listener
	address     string
	state       string
}

func (d *Daemon) configureBroutEndpoint() {
	e := &d.broutEndpoint
	e.configuring.Lock()
	defer e.configuring.Unlock()
	status := d.enrollmentStatus()
	address, off := d.broutEndpointAddress(status)
	e.mu.Lock()
	listening := e.listener != nil && e.address == address
	e.mu.Unlock()
	state := "off: " + off
	if !listening {
		e.stopListening()
	}
	if off == "" {
		bound, err := d.listenBrout(address)
		state = "serving " + bound
		if err != nil {
			state = "off: " + err.Error()
		} else if !status.IsHome() {
			state += ", forwarding to " + homeName(status)
		}
	}
	e.mu.Lock()
	changed := e.state != state
	e.state = state
	e.mu.Unlock()
	if changed {
		d.logf("brout endpoint: %s", state)
		d.publishFact(FactSettingChanged, setting.BroutState.Key, nil)
	}
}

func (d *Daemon) broutEndpointAddress(status enrollment.Status) (address, off string) {
	keySet := d.setting(setting.BroutTypeSafeKey) != ""
	switch {
	case !status.IsHome() && !keySet:
		return "", setting.BroutTypeSafeKey.Key + " is empty at " + homeName(status)
	case status.IsHome() && d.brout.router() == nil && !keySet:
		return "", setting.BroutTypeSafeKey.Key + " is empty"
	case status.IsHome() && d.brout.router() == nil:
		return "", "the TypeSafe key has not been read"
	}
	address = d.broutListen()
	if address == broutListenOff {
		return "", setting.BroutListen.Key + " is off"
	}
	return address, ""
}

func (d *Daemon) broutListen() string {
	if stored := strings.TrimSpace(d.store.GetSetting(setting.BroutListen.Key)); stored != "" {
		return stored
	}
	if address := config.BroutListen(); address != "" {
		return address
	}
	return setting.BroutListen.Default
}

func (d *Daemon) listenBrout(address string) (string, error) {
	e := &d.broutEndpoint
	e.mu.Lock()
	current := e.listener
	e.mu.Unlock()
	if current != nil {
		return current.Addr().String(), nil
	}
	listener, err := net.Listen("tcp", address)
	if err != nil {
		return "", err
	}
	if !d.life.Go("broutEndpoint", func() { d.acceptBrout(listener) }) {
		_ = listener.Close()
		return "", errors.New("the daemon is stopping")
	}
	e.mu.Lock()
	e.listener, e.address = listener, address
	e.mu.Unlock()
	return listener.Addr().String(), nil
}

func (d *Daemon) acceptBrout(listener net.Listener) {
	for {
		conn, err := listener.Accept()
		if err != nil {
			if !errors.Is(err, net.ErrClosed) {
				d.logf("brout endpoint: stopped accepting at %s: %v", listener.Addr(), err)
			}
			return
		}
		if d.enrollmentStatus().IsHome() {
			d.serveBrout(conn, "")
			continue
		}
		if !d.life.Go("broutForward", func() { d.forwardBrout(conn.(*net.TCPConn)) }) {
			_ = conn.Close()
		}
	}
}

func (d *Daemon) forwardBrout(local *net.TCPConn) {
	status := d.enrollmentStatus()
	home, name, err := d.homeConn(status)
	if err == nil {
		var channel ssh.Channel
		var requests <-chan *ssh.Request
		channel, requests, err = home.Open(d.life.Context(), bridgeBrout, nil)
		if err == nil {
			goTransport(func() { ssh.DiscardRequests(requests) })
			splice(home.Context(), local, channel)
			return
		}
		if refused, ok := errors.AsType[*bridge.CallRejected](err); ok {
			err = fmt.Errorf("%s refused brout's API: %s", name, refused.Reason)
		} else {
			err = d.homeUnreachable(name)
		}
	}
	d.serveBrout(local, err.Error())
}

func (d *Daemon) broutBridgeHandler(host string) func(*bridge.Conn, ssh.NewChannel) {
	return func(conn *bridge.Conn, incoming ssh.NewChannel) {
		if !d.life.Go("broutStream", func() {
			if !d.isOutpostConn(host, conn) {
				_ = incoming.Reject(ssh.Prohibited, "outpost bridge was replaced")
				return
			}
			server, relay, err := socketPair()
			if err != nil {
				_ = incoming.Reject(ssh.ResourceShortage, err.Error())
				return
			}
			channel, requests, err := incoming.Accept()
			if err != nil {
				_ = server.Close()
				_ = relay.Close()
				return
			}
			goTransport(func() { ssh.DiscardRequests(requests) })
			d.serveBrout(server, "")
			splice(conn.Context(), relay, channel)
		}) {
			_ = incoming.Reject(ssh.ResourceShortage, "daemon is stopping")
		}
	}
}

type halfCloser interface {
	io.ReadWriteCloser
	CloseWrite() error
}

func splice(ctx context.Context, a, b halfCloser) {
	stop := context.AfterFunc(ctx, func() {
		_ = a.Close()
		_ = b.Close()
	})
	defer stop()
	bEnded := make(chan struct{})
	goTransport(func() {
		defer close(bEnded)
		_, _ = io.Copy(a, b)
		_ = a.CloseWrite()
	})
	_, _ = io.Copy(b, a)
	_ = b.CloseWrite()
	<-bEnded
	_ = a.Close()
	_ = b.Close()
}

func (d *Daemon) serveBrout(conn net.Conn, unavailable string) {
	if !d.life.Go("broutConnection", func() {
		stop := context.AfterFunc(d.life.Context(), func() { _ = conn.Close() })
		defer stop()
		_ = (&http.Server{Handler: d.broutHandler(unavailable)}).Serve(newOneConnListener(conn))
	}) {
		_ = conn.Close()
	}
}

func (d *Daemon) closeBroutEndpoint() {
	e := &d.broutEndpoint
	e.configuring.Lock()
	defer e.configuring.Unlock()
	e.stopListening()
}

func (e *broutEndpoint) stopListening() {
	e.mu.Lock()
	listener := e.listener
	e.listener, e.address = nil, ""
	e.mu.Unlock()
	if listener != nil {
		_ = listener.Close()
	}
}

func (d *Daemon) broutEndpointState() string {
	e := &d.broutEndpoint
	e.mu.Lock()
	defer e.mu.Unlock()
	return e.state
}

func (d *Daemon) broutHandler(unavailable string) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if unavailable != "" {
			w.Header().Set("Connection", "close")
			writeBroutUnavailable(w, unavailable)
			return
		}
		current := d.brout.router()
		if current == nil {
			writeBroutUnavailable(w, "this attn home has no TypeSafe key")
			return
		}
		server.New(server.Options{Router: current}).ServeHTTP(w, r)
	})
}

func writeBroutUnavailable(w http.ResponseWriter, reason string) {
	body, _ := decision.Encode(&decision.Error{Type: "unavailable", Message: reason})
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(http.StatusServiceUnavailable)
	_, _ = w.Write(body)
}

func validateBroutListen(value string) error {
	value = strings.TrimSpace(value)
	if value == broutListenOff {
		return nil
	}
	host, port, err := net.SplitHostPort(value)
	ip := net.ParseIP(host)
	loopback := host == "localhost" || ip != nil && ip.IsLoopback()
	number, portErr := strconv.Atoi(port)
	if err != nil || !loopback || portErr != nil || number < 0 || number > 65535 {
		return fmt.Errorf("%s must be a loopback address and port, such as 127.0.0.1:7979, or off: %q is not", setting.BroutListen.Key, value)
	}
	return nil
}
