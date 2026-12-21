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
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/brout/decision"
	"github.com/victorarias/brout/gateway"
	"github.com/victorarias/brout/router"
	"github.com/victorarias/brout/server"
)

const (
	// The slowest of 1,076 TypeSafe calls in the stop-classifier eval took 1.10 s (F4 on s-8jexwq).
	broutRequestBudget                = 5 * time.Second
	BroutAttemptTimer  stepclock.Name = "brout_attempt"
	BroutRequestTimer  stepclock.Name = "brout_request"
	broutListenOff                    = "off"
)

func (d *Daemon) initBrout() {
	d.home.brout = gateway.New(gateway.Options{Store: broutHomeStore{d}, Clock: broutClock{d.clock}})
	d.home.broutServer = server.New(server.Options{Router: d.home.brout})
}

type broutLoad struct {
	mu        sync.Mutex
	reloadMu  sync.Mutex
	read      bool
	loading   bool
	err       error
	gen       uint64
	cancel    context.CancelFunc
	preloaded *broutPreloadedSecret
}

type broutPreloadedSecret struct {
	value string
	err   error
}

type broutKeychainFetch struct {
	hasLegacy    bool
	legacyValue  string
	legacyErr    error
	hasSecrets   bool
	secretsValue string
	secretsErr   error
}

func (d *Daemon) reloadBrout() {
	d.startBroutLoad(true)
}

func (d *Daemon) retryFailedBroutLoad() {
	d.startBroutLoad(false)
}

func (d *Daemon) startBroutLoad(force bool) {
	if !d.home.Active() {
		if !force {
			return
		}
		l := &d.home.broutLoad
		l.mu.Lock()
		l.gen++
		gen := l.gen
		oldCancel := l.cancel
		l.cancel = nil
		l.read, l.loading, l.err = true, false, nil
		l.mu.Unlock()
		if oldCancel != nil {
			oldCancel()
		}
		l.reloadMu.Lock()
		if d.isBroutLoadGen(gen) {
			_ = d.home.brout.Reload()
		}
		l.reloadMu.Unlock()
		d.configureBroutEndpoint()
		return
	}

	legacy := d.store.GetSetting(setting.BroutTypeSafeKey.Key)
	legacyInKeychain := legacy == setting.SecretInKeychain &&
		strings.TrimSpace(d.store.GetSetting(setting.BroutConfig.Key)) == ""
	secretsInKeychain := d.store.GetSetting(setting.BroutSecrets.Key) == setting.SecretInKeychain

	l := &d.home.broutLoad
	l.mu.Lock()
	if !force && (!l.read || l.err == nil || l.loading) {
		l.mu.Unlock()
		return
	}
	l.gen++
	gen := l.gen
	oldCancel := l.cancel
	if legacy == "" && !secretsInKeychain {
		l.cancel, l.loading = nil, false
		l.mu.Unlock()
		if oldCancel != nil {
			oldCancel()
		}
		d.finishBroutLoad(gen, broutKeychainFetch{})
		return
	}
	homeCtx, ok := d.home.Context()
	if !ok {
		l.mu.Unlock()
		return
	}
	waitCtx, cancel := context.WithCancel(homeCtx)
	l.cancel = cancel
	l.loading = true
	if force {
		l.read, l.err = false, nil
	}
	l.mu.Unlock()
	if oldCancel != nil {
		oldCancel()
	}
	d.configureBroutEndpoint()
	daemonID := d.store.KeychainDaemonID()
	answer := make(chan broutKeychainFetch, 1)
	release := d.clock.Hold()
	started := d.life.Go("broutReload", func() {
		defer release()
		defer cancel()
		select {
		case fetched := <-answer:
			d.finishBroutLoad(gen, fetched)
		case <-waitCtx.Done():
		}
	})
	if !started {
		release()
		cancel()
		l.mu.Lock()
		if l.gen == gen {
			l.loading, l.cancel = false, nil
		}
		l.mu.Unlock()
		return
	}
	if !legacyInKeychain && !secretsInKeychain {
		answer <- broutKeychainFetch{}
		return
	}
	go func() {
		var fetched broutKeychainFetch
		if legacyInKeychain {
			fetched.hasLegacy = true
			fetched.legacyValue, fetched.legacyErr = store.ReadSecretInKeychain(daemonID, setting.BroutTypeSafeKey.Key)
		}
		if secretsInKeychain {
			fetched.hasSecrets = true
			fetched.secretsValue, fetched.secretsErr = store.ReadSecretInKeychain(daemonID, setting.BroutSecrets.Key)
		}
		answer <- fetched
	}()
}

func (d *Daemon) isBroutLoadGen(gen uint64) bool {
	l := &d.home.broutLoad
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.gen == gen
}

func (d *Daemon) finishBroutLoad(gen uint64, fetched broutKeychainFetch) {
	l := &d.home.broutLoad
	l.reloadMu.Lock()
	defer l.reloadMu.Unlock()
	if !d.isBroutLoadGen(gen) {
		return
	}
	var failed []string
	convertedSecrets, conversionErr := d.convertTypeSafeKeyWith(fetched)
	if !d.isBroutLoadGen(gen) {
		return
	}
	var preloaded *broutPreloadedSecret
	if convertedSecrets != nil {
		preloaded = &broutPreloadedSecret{value: *convertedSecrets}
	} else if fetched.hasSecrets {
		preloaded = &broutPreloadedSecret{value: fetched.secretsValue, err: fetched.secretsErr}
	}
	l.mu.Lock()
	if l.gen != gen {
		l.mu.Unlock()
		return
	}
	l.preloaded = preloaded
	l.mu.Unlock()
	reloadErr := d.home.brout.Reload()
	l.mu.Lock()
	l.preloaded = nil
	if l.gen != gen {
		l.mu.Unlock()
		return
	}
	if reloadErr != nil {
		failed = append(failed, setting.BroutConfig.Key+": "+reloadErr.Error())
	}
	if conversionErr != nil {
		conversionFailure := setting.BroutTypeSafeKey.Key + ": " + conversionErr.Error()
		if len(d.home.brout.Routing()) == 0 {
			failed = append([]string{conversionFailure}, failed...)
		} else {
			d.logf("brout: serving the document while %s", conversionFailure)
		}
	}
	var err error
	if len(failed) > 0 {
		err = errors.New(strings.Join(failed, "; "))
		d.logf("brout: load: %v", err)
	}
	l.read, l.loading, l.err, l.cancel = true, false, err, nil
	l.mu.Unlock()
	d.configureBroutEndpoint()
}

func (d *Daemon) cancelBroutLoad(err error) {
	l := &d.home.broutLoad
	l.mu.Lock()
	l.gen++
	cancel := l.cancel
	l.cancel = nil
	l.read, l.loading, l.err = true, false, err
	l.mu.Unlock()
	if cancel != nil {
		cancel()
	}
}

func (d *Daemon) broutUnavailableReason() string {
	if !d.home.Active() {
		return ""
	}
	l := &d.home.broutLoad
	l.mu.Lock()
	read, err := l.read, l.err
	l.mu.Unlock()
	switch {
	case !read:
		return setting.BroutConfig.Key + " is not read yet"
	case err != nil:
		return err.Error()
	default:
		return ""
	}
}

func (d *Daemon) broutHomeOff() string {
	if idle := d.home.IdleReason(); idle != "" {
		return idle
	}
	l := &d.home.broutLoad
	l.mu.Lock()
	read, err := l.read, l.err
	l.mu.Unlock()
	switch {
	case !read:
		return setting.BroutConfig.Key + " is not read yet"
	case err != nil:
		return err.Error()
	case len(d.home.brout.Routing()) == 0:
		return "no routing entry"
	}
	return ""
}

func (d *Daemon) broutDecides() bool {
	return d.home.Active() && d.broutHomeOff() == ""
}

func copiedBroutRoutes(document string) bool {
	doc, err := parseBroutDocument(document)
	return err == nil && len(doc.Routing) > 0
}

type broutClock struct{ clock *stepclock.Clock }

func (c broutClock) Now() time.Time { return c.clock.Now() }

func (c broutClock) AfterFunc(d time.Duration, f func()) func() bool {
	return c.clock.AfterFunc(BroutAttemptTimer, d, f).Stop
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
	if status.IsHome() {
		if off := d.broutHomeOff(); off != "" {
			return "", off
		}
	} else if !copiedBroutRoutes(d.setting(setting.BroutConfig)) {
		return "", "no routing entry at " + homeName(status)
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
		d.serveBrout(conn, http.HandlerFunc(d.answerBroutEndpoint))
	}
}

func (d *Daemon) answerBroutEndpoint(w http.ResponseWriter, r *http.Request) {
	if d.enrollmentStatus().IsHome() {
		d.answerBrout(w, r)
		return
	}
	d.forwardBrout(w, r)
}

func (d *Daemon) forwardBrout(w http.ResponseWriter, r *http.Request) {
	home, name, err := d.homeConn(d.enrollmentStatus())
	if err != nil {
		writeBroutUnavailable(w, err.Error())
		return
	}
	channel, requests, err := home.Open(r.Context(), bridgeBrout, nil)
	if refused, ok := errors.AsType[*bridge.CallRejected](err); ok {
		writeBroutUnavailable(w, fmt.Sprintf("%s refused brout's API: %s", name, refused.Reason))
		return
	}
	if err != nil {
		writeBroutUnavailable(w, d.homeUnreachable(name).Error())
		return
	}
	goTransport(func() { bridge.DiscardRequests(requests) })
	out := r.Clone(r.Context())
	out.RequestURI = ""
	answer, done, err := roundTripOverChannel(channel, out)
	if err != nil {
		writeBroutUnavailable(w, fmt.Sprintf("lost %s during this call; it may have run", name))
		return
	}
	defer done()
	relayAnswer(w, answer)
}

func (d *Daemon) broutBridgeHandler(slot *bridgeSessionSlot) func(*bridge.Conn, bridge.NewChannel) {
	return func(_ *bridge.Conn, incoming bridge.NewChannel) {
		session := slot.Get()
		if ok, stopping := session.Serve("broutStream", func(ctx context.Context) {
			server, relay, err := socketPair()
			if err != nil {
				_ = incoming.Reject(bridge.ResourceShortage, err.Error())
				return
			}
			channel, requests, err := incoming.Accept()
			if err != nil {
				_ = server.Close()
				_ = relay.Close()
				return
			}
			goTransport(func() { bridge.DiscardRequests(requests) })
			d.serveBrout(server, http.HandlerFunc(d.answerBrout))
			splice(ctx, relay, channel)
		}); !ok {
			rejectBridgeChannel(incoming, stopping)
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

func (d *Daemon) serveBrout(conn net.Conn, handler http.Handler) {
	if !d.life.Go("broutConnection", func() {
		stop := context.AfterFunc(d.life.Context(), func() { _ = conn.Close() })
		defer stop()
		_ = (&http.Server{Handler: handler}).Serve(newOneConnListener(conn))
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

func (d *Daemon) answerBrout(w http.ResponseWriter, r *http.Request) {
	if !d.broutDecides() {
		reason := d.broutHomeOff()
		d.retryFailedBroutLoad()
		if reason == "" {
			reason = "this attn home has no routing entry"
		}
		writeBroutUnavailable(w, reason)
		return
	}
	d.home.broutServer.ServeHTTP(w, r)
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
