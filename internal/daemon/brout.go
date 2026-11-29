package daemon

import (
	"errors"
	"fmt"
	"net"
	"net/http"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/brout/decision"
	"github.com/victorarias/brout/provider"
	"github.com/victorarias/brout/provider/systemone"
	"github.com/victorarias/brout/router"
	"github.com/victorarias/brout/server"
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

type broutEndpoint struct {
	configuring sync.Mutex
	mu          sync.Mutex
	server      *http.Server
	address     string
	state       string
}

func (d *Daemon) configureBroutEndpoint() {
	e := &d.broutEndpoint
	e.configuring.Lock()
	defer e.configuring.Unlock()
	address, off := d.broutEndpointAddress()
	e.mu.Lock()
	serving := e.server != nil && e.address == address
	e.mu.Unlock()
	if serving {
		return
	}
	e.stop()
	state := "off: " + off
	if off == "" {
		state = d.startBroutEndpoint(address)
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

func (d *Daemon) broutEndpointAddress() (address, off string) {
	switch {
	case !d.enrollmentStatus().IsHome():
		return "", "this machine is an outpost"
	case d.brout.router() == nil && d.setting(setting.BroutTypeSafeKey) == "":
		return "", setting.BroutTypeSafeKey.Key + " is empty"
	case d.brout.router() == nil:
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

func (d *Daemon) startBroutEndpoint(address string) string {
	listener, err := net.Listen("tcp", address)
	if err != nil {
		return "off: " + err.Error()
	}
	srv := &http.Server{Handler: d.broutHandler()}
	if !d.life.Go("broutEndpoint", func() { _ = srv.Serve(listener) }) {
		_ = listener.Close()
		return "off: the daemon is stopping"
	}
	e := &d.broutEndpoint
	e.mu.Lock()
	e.server, e.address = srv, address
	e.mu.Unlock()
	return "serving " + listener.Addr().String()
}

func (d *Daemon) closeBroutEndpoint() {
	e := &d.broutEndpoint
	e.configuring.Lock()
	defer e.configuring.Unlock()
	e.stop()
}

func (e *broutEndpoint) stop() {
	e.mu.Lock()
	srv := e.server
	e.server, e.address = nil, ""
	e.mu.Unlock()
	if srv != nil {
		_ = srv.Close()
	}
}

func (d *Daemon) broutEndpointState() string {
	e := &d.broutEndpoint
	e.mu.Lock()
	defer e.mu.Unlock()
	return e.state
}

func (d *Daemon) broutHandler() http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		current := d.brout.router()
		if current == nil {
			body, _ := decision.Encode(&decision.Error{Type: "unavailable", Message: "this attn home has no TypeSafe key"})
			w.Header().Set("Content-Type", "application/json")
			w.WriteHeader(http.StatusServiceUnavailable)
			_, _ = w.Write(body)
			return
		}
		server.New(server.Options{Router: current}).ServeHTTP(w, r)
	})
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
