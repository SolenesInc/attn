package daemon

import (
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"path/filepath"
	"slices"
	"strings"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/enrollment"
	"github.com/victorarias/attn/internal/outpostssh"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/store"
)

// maxHomeRedialDelay caps backoff for an app machine redialing its home at 30 s (shorter than maxOutpostRetryDelay's
// 128 s because the user's app waits on this link; waitHomeRedial resets backoff on sleep-wake, and retry_home or
// enrollment join redials immediately).
const maxHomeRedialDelay = 30 * time.Second

// maxReverseHeader is a tripwire: a header holds a machine name.
const maxReverseHeader = 4 << 10

const reverseBridgeTransport = "tls"

type reverseHeader struct {
	Join      string `json:"join,omitempty"`
	DaemonID  string `json:"daemon_id,omitempty"`
	Transport string `json:"transport,omitempty"`
}

type reverseArrival struct {
	conn     *bridge.Conn
	slot     *bridgeSessionSlot
	seen     *bridge.Pin
	err      error
	recorded chan struct{}
}

func (a reverseArrival) close() {
	if a.conn != nil {
		_ = a.conn.Close()
	}
}

func (d *Daemon) startReverseBridgeSocket() error {
	listen := d.outpost.listen
	if listen == nil {
		listen = listenBridgeSocket
	}
	listener, err := listen("unix", filepath.Join(d.dataRoot, "reverse-bridge.sock"))
	if err != nil {
		return err
	}
	context.AfterFunc(d.life.Context(), func() { _ = listener.Close() })
	if !d.life.Go("reverseBridgeSocket", func() {
		for {
			raw, err := listener.Accept()
			if err != nil {
				return
			}
			if !d.life.Go("reverseBridge", func() { d.acceptReverseBridge(raw) }) {
				_ = raw.Close()
			}
		}
	}) {
		_ = listener.Close()
	}
	return nil
}

func (d *Daemon) acceptReverseBridge(raw net.Conn) {
	header, err := readReverseHeader(raw)
	if err != nil {
		_ = raw.Close()
		d.logf("reverse bridge: %v", err)
		return
	}
	var row store.Machine
	known := false
	joining := false
	slot := &bridgeSessionSlot{}
	recorded := make(chan struct{})
	handlers := d.homeHandlers(slot)
	conn, seen, err := bridge.Dial(d.life.Context(), bridge.DialConfig{Conn: raw, Self: d.bridgeIdentity(), SSH: header.Transport == "", HandlersAfter: recorded, Claimed: d.pinnedHostKey(header.DaemonID), Recognize: func(hostKey string) (bridge.Recognized, *bridge.Refusal) {
		found, refusal := d.recognizeReverseMachine(hostKey, header.Join)
		switch {
		case refusal != nil:
			return bridge.Recognized{}, refusal
		case found != nil:
			row, known = *found, true
			return bridge.Recognized{Pin: &bridge.Pin{HostKey: row.HostKey, DaemonID: row.DaemonID}, Handlers: handlers}, nil
		default:
			joining = true
			return bridge.Recognized{Handlers: handlers}, nil
		}
	}})
	arrival := reverseArrival{conn: conn, slot: slot, seen: seen, err: err, recorded: recorded}
	if peer, ok := joiningPeer(conn, err); !known && joining && seen != nil && ok {
		row, err = d.addReverseMachine(cmp.Or(peer.MachineID, uuid.NewString()), header.Join, *seen)
		known = err == nil
	}
	if !known {
		arrival.close()
		d.logf("reverse bridge from %s refused: %v", header.Join, err)
		return
	}
	d.deliverReverseArrival(row.ID, arrival)
}

func (d *Daemon) pinnedHostKey(daemonID string) string {
	rows, err := d.store.ListOutposts()
	if daemonID == "" || err != nil {
		return ""
	}
	for _, row := range rows {
		if row.DaemonID == daemonID {
			return row.HostKey
		}
	}
	return ""
}

func joiningPeer(conn *bridge.Conn, err error) (bridge.Identity, bool) {
	var refusal *bridge.Refusal
	switch {
	case err == nil:
		return conn.Peer(), true
	case errors.As(err, &refusal) && refusal.Reason == "build" && refusal.Peer != nil:
		return *refusal.Peer, true
	}
	return bridge.Identity{}, false
}

func readReverseHeader(raw net.Conn) (reverseHeader, error) {
	deadline := bridge.StartAnswerDeadline(raw)
	defer deadline.Stop()
	var line []byte
	var next [1]byte
	for next[0] != '\n' {
		if len(line) > maxReverseHeader {
			return reverseHeader{}, fmt.Errorf("reverse bridge header is longer than %d bytes", maxReverseHeader)
		}
		if _, err := io.ReadFull(raw, next[:]); err != nil {
			return reverseHeader{}, fmt.Errorf("read reverse bridge header: %w", err)
		}
		line = append(line, next[0])
	}
	var header reverseHeader
	if err := json.Unmarshal(line, &header); err != nil {
		return reverseHeader{}, fmt.Errorf("parse reverse bridge header %q: %w", line, err)
	}
	if err := deadline.Met(); err != nil {
		return reverseHeader{}, fmt.Errorf("read reverse bridge header: %w", err)
	}
	return header, nil
}

func (d *Daemon) recognizeReverseMachine(hostKey, joining string) (*store.Machine, *bridge.Refusal) {
	home := d.bridgeIdentity().Name
	if status := d.enrollmentStatus(); !status.IsHome() {
		moved := cmp.Or(status.HomeName, status.HomeID)
		return nil, &bridge.Refusal{Reason: "disabled", Detail: fmt.Sprintf("%s is an outpost of %s, so no machine can dial it as its home; on this machine, run attn enrollment join with the ssh destination of %s", home, moved, moved)}
	}
	rows, err := d.store.ListOutposts()
	if err != nil {
		return nil, &bridge.Refusal{Reason: "identity", Detail: fmt.Sprintf("home %s cannot read its machines: %v", home, err)}
	}
	for _, row := range rows {
		if row.HostKey != hostKey {
			continue
		}
		if !row.Reverse() {
			return nil, &bridge.Refusal{Reason: "duplicate", Detail: fmt.Sprintf("home %s already has this machine as outpost %s (%s), which it dials; remove that outpost before this machine joins", home, row.Name, row.Destination)}
		}
		return &row, nil
	}
	if joining == "" {
		return nil, &bridge.Refusal{Reason: "removed", Detail: fmt.Sprintf("home %s has no machine with this host key: it was removed there; run attn enrollment join to join again", home)}
	}
	if refusal := d.home.Refusal(fmt.Sprintf("%s is not accepting new machines right now", home)); refusal != "" {
		return nil, &bridge.Refusal{Reason: "disabled", Detail: refusal}
	}
	if own, err := bridge.PublicHostKey(filepath.Join(d.dataRoot, "bridge_host_key")); err == nil && own == hostKey {
		return nil, &bridge.Refusal{Reason: "self", Detail: fmt.Sprintf("%s is this machine's own daemon; join a home on another machine", home)}
	}
	if err := d.refuseMachineNameTaken(joining); err != nil {
		return nil, &bridge.Refusal{Reason: "name", Detail: fmt.Sprintf("home %s refuses the name: %v; join under another with attn enrollment join --name <name>", home, err)}
	}
	return nil, nil
}

func (d *Daemon) addReverseMachine(id, name string, seen bridge.Pin) (store.Machine, error) {
	r := &d.home.outposts
	r.actions.Lock()
	defer r.actions.Unlock()
	if refusal := d.home.Refusal("this machine is an outpost; add a machine at its home"); refusal != "" {
		return store.Machine{}, protocol.Refuse(protocol.RefusalWrongState, "%s", refusal)
	}
	if conflict := d.outpostConflict(id, seen.HostKey, seen.DaemonID, id); conflict != nil {
		return store.Machine{}, conflict
	}
	if strings.TrimSpace(name) == "" {
		name = seen.DaemonID
	}
	row, err := d.store.AddReverseMachine(id, name, seen.HostKey, seen.DaemonID, busFact(FactOutpostChanged, id))
	if err != nil {
		return store.Machine{}, fmt.Errorf("add machine %s: %w", name, err)
	}
	d.startOutpostDial(row)
	d.configureNotebookSync()
	d.announceCommitted()
	return row, nil
}

func (r *outpostsRuntime) arrivalsLocked(id string) chan reverseArrival {
	if r.arrivals == nil {
		r.arrivals = map[string]chan reverseArrival{}
	}
	if r.arrivals[id] == nil {
		r.arrivals[id] = make(chan reverseArrival, 1)
	}
	return r.arrivals[id]
}

func (d *Daemon) deliverReverseArrival(id string, arrival reverseArrival) {
	r := &d.home.outposts
	r.actions.Lock()
	defer r.actions.Unlock()
	rows, err := d.store.ListOutposts()
	if err != nil || !slices.ContainsFunc(rows, func(row store.Machine) bool { return row.ID == id }) || !d.enrollmentStatus().IsHome() {
		arrival.close()
		return
	}
	r.mu.Lock()
	arrivals := r.arrivalsLocked(id)
	var current *bridgeSession
	if run := r.dialers[id]; run != nil {
		current = run.session
	}
	r.mu.Unlock()
	if current != nil {
		current.Cancel()
		_ = current.Conn().Close()
	}
	for {
		select {
		case arrivals <- arrival:
			return
		default:
		}
		select {
		case stale := <-arrivals:
			stale.close()
		default:
		}
	}
}

func (d *Daemon) forgetReverseArrivals(id string) {
	r := &d.home.outposts
	r.mu.Lock()
	arrivals := r.arrivals[id]
	delete(r.arrivals, id)
	r.mu.Unlock()
	if arrivals == nil {
		return
	}
	select {
	case stale := <-arrivals:
		stale.close()
	default:
	}
}

func (d *Daemon) awaitReverseOutpost(ctx context.Context, row store.Machine, run *outpostDial) {
	r := &d.home.outposts
	r.mu.Lock()
	arrivals := r.arrivalsLocked(row.ID)
	r.mu.Unlock()
	for {
		select {
		case <-ctx.Done():
			return
		case arrival := <-arrivals:
			pin := &bridge.Pin{HostKey: row.HostKey, DaemonID: row.DaemonID}
			if _, _, stop, _ := d.outpostDialed(ctx, &row, run, nil, pin, arrival.conn, arrival.slot, arrival.seen, arrival.err, arrival.recorded); stop {
				return
			}
		}
	}
}

func refuseReverse(row store.Machine, action string) error {
	return protocol.Refuse(protocol.RefusalWrongState, "%s dials this home, so the home cannot %s it; do that on %s itself", row.Name, action, row.Name)
}

type homeDial struct {
	destination string
	joining     bool
	name        string
	cancel      context.CancelFunc
	done        chan struct{}
	retry       chan struct{}
	outcome     chan error
}

func (h *homeDial) report(err error) {
	select {
	case h.outcome <- err:
	default:
	}
}

func (h *homeDial) kick() {
	select {
	case h.retry <- struct{}{}:
	default:
	}
}

func (d *Daemon) dialsHome() bool {
	status := d.enrollmentStatus()
	return status.IsOutpost() && status.Dial != ""
}

func (d *Daemon) redialHome() {
	r := &d.outpost
	r.mu.Lock()
	dial := r.dial
	r.mu.Unlock()
	if dial != nil {
		dial.kick()
	}
}

func (d *Daemon) homeLostState() string {
	r := &d.outpost
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.dial != nil {
		return "dialing"
	}
	return "off"
}

func (d *Daemon) homeSSH(destination string) *outpostssh.Client {
	client := outpostssh.For(destination, outpostssh.ControlPath(config.InstanceLabel(), d.daemonInstanceID), config.InstanceLabel())
	client.Home = true
	return client
}

func (d *Daemon) configureHomeDial() {
	status := d.enrollmentStatus()
	want := ""
	if status.IsOutpost() {
		want = status.Dial
	}
	r := &d.outpost
	r.mu.Lock()
	current, listening := r.dial, r.listener != nil
	r.mu.Unlock()
	if !listening || current != nil && current.destination == want {
		return
	}
	d.stopHomeDial(current)
	if want != "" {
		d.startHomeDial(want, false, "")
	}
}

func (d *Daemon) stopHomeDial(dial *homeDial) {
	if dial == nil {
		return
	}
	dial.cancel()
	<-dial.done
	r := &d.outpost
	r.mu.Lock()
	run, stopped := r.listener, r.dial == dial
	if stopped {
		r.dial = nil
	}
	r.mu.Unlock()
	if err := d.homeSSH(dial.destination).ExitMaster(d.life.Context()); err != nil {
		d.logf("home dial %s: stop ssh master: %v", dial.destination, err)
	}
	if stopped {
		d.setOutpostListenerState(run, "off", nil)
	}
}

func (d *Daemon) startHomeDial(destination string, joining bool, name string) *homeDial {
	ctx, cancel := context.WithCancel(d.life.Context())
	dial := &homeDial{destination: destination, joining: joining, name: name, cancel: cancel, done: make(chan struct{}), retry: make(chan struct{}, 1), outcome: make(chan error, 1)}
	r := &d.outpost
	r.mu.Lock()
	r.dial = dial
	run := r.listener
	r.mu.Unlock()
	if !d.life.Go("homeDial", func() { defer close(dial.done); d.runHomeDial(ctx, dial, run) }) {
		cancel()
		close(dial.done)
	}
	return dial
}

func (d *Daemon) runHomeDial(ctx context.Context, dial *homeDial, run *outpostListener) {
	retryDelay := bridge.ReconnectInterval
	d.setOutpostListenerState(run, "dialing", nil)
	for ctx.Err() == nil {
		dialed := stepclock.Process().Now()
		bridged, err := d.dialHomeOnce(ctx, dial, run)
		if ctx.Err() != nil {
			dial.report(ctx.Err())
			return
		}
		dial.report(err)
		var refusal *bridge.Refusal
		var sshError *outpostssh.Error
		if errors.As(err, &refusal) && refusal.Reason == "removed" && d.leaveRemovedHome(refusal) {
			return
		}
		state, delay := "dialing", retryDelay
		switch {
		case err == nil && stepclock.Process().Now().Sub(dialed) >= bridge.ReconnectInterval:
			delay, retryDelay = 0, bridge.ReconnectInterval
		case err == nil:
			delay, retryDelay = bridge.ReconnectInterval, bridge.ReconnectInterval
		case refusal != nil, errors.As(err, &sshError) && sshError.Connectable():
			state, delay = "refused", max(retryDelay, bridge.RefusedRetryInterval)
			if refusal != nil && refusal.Reason == "build" && refusal.Peer != nil {
				err = d.homeRefusedByBuild(dial.destination, *refusal.Peer, err)
			}
		}
		if err != nil {
			retryDelay = min(delay*2, maxHomeRedialDelay)
			d.logf("home dial %s %s: %v; redialing in %s", dial.destination, state, err, delay)
		}
		cause := err
		if bridged != nil {
			cause = bridged.Err()
		}
		d.setOutpostListenerState(run, state, cause)
		if delay == 0 {
			continue
		}
		woke, ok := waitHomeRedial(ctx, dial, delay)
		if !ok {
			return
		}
		if woke {
			retryDelay = bridge.ReconnectInterval
		}
	}
}

func (d *Daemon) dialHomeOnce(ctx context.Context, dial *homeDial, run *outpostListener) (*bridge.Conn, error) {
	client := d.homeSSH(dial.destination)
	if err := client.EnsureMaster(ctx); err != nil {
		return nil, err
	}
	pipe, err := client.ReverseBridge(ctx)
	if err != nil {
		return nil, err
	}
	header := reverseHeader{DaemonID: d.bridgeIdentity().DaemonID, Transport: reverseBridgeTransport}
	if dial.joining {
		header.Join = dial.name
	}
	line, err := json.Marshal(header)
	if err == nil {
		_, err = pipe.Write(append(line, '\n'))
	}
	if err != nil {
		_ = pipe.Close()
		return nil, err
	}
	var bridged *bridge.Conn
	err = bridge.ServeConn(ctx, pipe, d.outpostServerConfig(run, dial.destination), func(conn *bridge.Conn) {
		bridged = conn
		dial.joining = false
		d.acceptOutpostBridge(run, conn)
		d.homeBridged()
		dial.report(nil)
	})
	if refusal := (*bridge.Refusal)(nil); errors.As(err, &refusal) && refusal.Reason == "build" {
		dial.joining = false
	}
	return bridged, err
}

func waitHomeRedial(ctx context.Context, dial *homeDial, delay time.Duration) (woke, ok bool) {
	started := time.Now()
	timer := stepclock.NewTimer(bridge.RetryTimer, delay)
	defer timer.Stop()
	select {
	case <-ctx.Done():
		return false, false
	case <-dial.retry:
		return true, true
	case <-timer.C():
		slept := time.Now().Round(0).Sub(started.Round(0)) - time.Since(started)
		return slept > delay, true
	}
}

func (d *Daemon) leaveRemovedHome(refusal *bridge.Refusal) bool {
	status := d.enrollmentStatus()
	if refusal.Peer == nil || !status.IsOutpost() || refusal.Peer.HomeID != status.HomeID {
		return false
	}
	if _, err := enrollment.Leave(d.dataRoot, status.HomeID); err != nil {
		d.logf("home %s removed this machine, but leaving it failed: %v", status.HomeID, err)
		return false
	}
	d.logf("home %s removed this machine; it is its own home again", status.HomeID)
	d.life.Go("leaveRemovedHome", func() {
		if err := d.dropStaleCopy(); err != nil {
			d.logf("drop the copy of home %s: %v", status.HomeID, err)
		}
	})
	return true
}

func (d *Daemon) openSessionNames() []string {
	var names []string
	for _, session := range d.store.List("") {
		if d.copiedSession(session.ID) {
			continue
		}
		name := string(session.ID)
		if session.Label != "" {
			name = fmt.Sprintf("%s (%s)", session.Label, session.ID)
		}
		names = append(names, name)
	}
	return names
}

func (d *Daemon) ownSessionsRefusal(home bridge.Identity) *bridge.Refusal {
	if !d.enrollmentStatus().IsHome() {
		return nil
	}
	names := d.openSessionNames()
	if len(names) == 0 {
		return nil
	}
	return &bridge.Refusal{Reason: "sessions", Detail: fmt.Sprintf("this machine is its own home and has %d open session(s): %s; close them before it joins home %s", len(names), strings.Join(names, ", "), home.Name)}
}

func (d *Daemon) joinHome(ctx context.Context, destination, name string) (protocol.HomeDial, error) {
	if err := validateOutpostDestination(destination); err != nil {
		return protocol.HomeDial{}, err
	}
	if name = strings.TrimSpace(name); name == "" {
		self, err := d.store.SelfMachine()
		if err != nil {
			return protocol.HomeDial{}, err
		}
		name = cmp.Or(self.Name, d.bridgeIdentity().Name)
	}
	status := d.enrollmentStatus()
	r := &d.outpost
	r.mu.Lock()
	current := r.dial
	r.mu.Unlock()
	switch {
	case status.IsOutpost() && status.Dial == destination && current != nil:
		current.kick()
		return d.homeDialState(), nil
	case status.IsOutpost():
		return d.pointHomeDialAt(ctx, status, current, destination)
	}
	if names := d.openSessionNames(); len(names) > 0 {
		return protocol.HomeDial{}, protocol.Refuse(protocol.RefusalWrongState, "this machine is its own home and has %d open session(s): %s; close them before it joins a home", len(names), strings.Join(names, ", "))
	}
	d.stopHomeDial(current)
	dial := d.startHomeDial(destination, true, name)
	var err error
	select {
	case err = <-dial.outcome:
	case <-ctx.Done():
		err = ctx.Err()
	}
	if err != nil && d.enrollmentStatus().Dial != destination {
		d.stopHomeDial(dial)
	}
	return d.homeDialState(), err
}

func (d *Daemon) pointHomeDialAt(ctx context.Context, status enrollment.Status, current *homeDial, destination string) (protocol.HomeDial, error) {
	d.stopHomeDial(current)
	dial := d.startHomeDial(destination, false, "")
	var err error
	select {
	case err = <-dial.outcome:
	case <-ctx.Done():
		err = ctx.Err()
	}
	if err != nil {
		if d.enrollmentStatus().Dial != destination {
			d.stopHomeDial(dial)
			if status.Dial != "" {
				d.startHomeDial(status.Dial, false, "")
			}
			return d.homeDialState(), protocol.Refuse(protocol.RefusalWrongState, "this machine is enrolled to home %s and %s did not take it: %v; to join another home, run {attn enrollment leave} first", status.HomeID, destination, err)
		}
		return d.homeDialState(), err
	}
	return d.homeDialState(), nil
}

func (d *Daemon) homeDialState() protocol.HomeDial {
	state, _, lastError := d.outpostSettings()
	result := protocol.HomeDial{Destination: d.enrollmentStatus().Dial, State: state}
	if lastError != "" {
		result.LastError = protocol.Ptr(lastError)
	}
	return result
}

func (d *Daemon) handleJoinHome(ctx context.Context, conn net.Conn, msg *protocol.JoinHomeMessage) {
	dial, err := d.joinHome(ctx, msg.Destination, protocol.Deref(msg.Name))
	if err != nil {
		d.sendError(conn, err.Error())
		return
	}
	_ = json.NewEncoder(conn).Encode(protocol.Response{Ok: true, HomeDial: &dial})
}

func (d *Daemon) handleHomeDialStatus(conn net.Conn) {
	dial := d.homeDialState()
	_ = json.NewEncoder(conn).Encode(protocol.Response{Ok: true, HomeDial: &dial})
}
