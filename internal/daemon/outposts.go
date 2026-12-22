package daemon

import (
	"cmp"
	"context"
	"errors"
	"fmt"
	"net"
	"runtime"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/enrollment"
	"github.com/victorarias/attn/internal/outpostbuild"
	"github.com/victorarias/attn/internal/outpostssh"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/store"
)

type outpostDial struct {
	commandSession protocol.SessionID
	commandExit    chan int
	cancel         context.CancelFunc
	done           chan struct{}
	session        *bridgeSession
	state          bridge.State
	since          string
	build          string
	hostMissing    bool
	lastError      error
	lastErrorAt    string
	connectable    bool
	notebook       *protocol.OutpostNotebook
	platform       string
}

// maxOutpostRetryDelay caps exponential backoff for unreachable outposts at six doublings of bridge.ReconnectInterval
// (2 s -> 128 s), keeping idle SSH retries infrequent while RepairOutpost resets the delay immediately.
const maxOutpostRetryDelay = 128 * time.Second

type outpostRemote interface {
	EnsureMaster(context.Context) error
	ExitMaster(context.Context) error
	Probe(context.Context) (outpostssh.Probe, error)
	Bridge(context.Context) (net.Conn, error)
	Stage(context.Context, outpostbuild.Binaries, bridge.Build, func(string)) error
	Switch(context.Context, outpostbuild.Binaries, bridge.Build, bool, *outpostssh.Pusher) error
	StopDaemon(context.Context) error
	Remove(context.Context, enrollment.Home) error
	InstallPath() string
	MasterCommand() []string
}

type outpostsRuntime struct {
	actions  sync.Mutex
	mu       sync.Mutex
	dialers  map[string]*outpostDial
	pushes   map[string]*outpostPush
	changed  chan struct{}
	remote   func(store.Machine) outpostRemote
	arrivals map[string]chan reverseArrival
}

func (d *Daemon) configureOutposts() {
	r := &d.home.outposts
	r.actions.Lock()
	defer r.actions.Unlock()
	r.mu.Lock()
	for _, push := range r.pushes {
		push.cancel()
	}
	pushes := r.pushes
	r.pushes = nil
	r.mu.Unlock()
	for _, push := range pushes {
		<-push.done
	}
	r.mu.Lock()
	old := r.dialers
	r.mu.Unlock()
	for _, run := range old {
		run.cancel()
	}
	for _, run := range old {
		<-run.done
	}
	rows, err := d.store.ListOutposts()
	if err != nil {
		d.logf("list outposts: %v", err)
		return
	}
	d.configureNotebookSync()
	home := d.enrollmentStatus().IsHome()
	if !home {
		for _, row := range rows {
			d.closeOutpostCommand(row.ID)
		}
	}
	facts := make([]bus.Event, 0, len(rows))
	for _, row := range rows {
		if home {
			d.startOutpostDial(row)
		} else if row.Reverse() {
			d.forgetReverseArrivals(row.ID)
		} else {
			if err := d.outpostSSH(row).ExitMaster(d.life.Context()); err != nil {
				d.logf("stop outpost master %s: %v", row.Name, err)
			}
		}
		facts = append(facts, bus.Event{Name: FactOutpostChanged, Subject: row.ID})
	}
	d.publishFacts(facts)
}

func (d *Daemon) startOutpostDial(row store.Machine) *outpostDial {
	ctx, cancel := context.WithCancel(d.life.Context())
	state := bridge.StateConnecting
	if row.Reverse() {
		state = bridge.StateLost
	}
	run := &outpostDial{cancel: cancel, done: make(chan struct{}), state: state, since: time.Now().UTC().Format(time.RFC3339Nano), platform: row.Platform}
	r := &d.home.outposts
	r.mu.Lock()
	if r.dialers == nil {
		r.dialers = make(map[string]*outpostDial)
	}
	commands, lookupErr := d.store.UnfinishedOutpostTerminals(row.ID)
	if previous := r.dialers[row.ID]; previous != nil {
		run.build, run.lastError, run.lastErrorAt = previous.build, previous.lastError, previous.lastErrorAt
		run.connectable, run.platform = previous.connectable, cmp.Or(previous.platform, row.Platform)
		if len(commands) > 0 && previous.state == bridge.StateRefused {
			run.state, run.since = previous.state, previous.since
		}
	}
	if len(commands) > 0 {
		run.commandSession = commands[0]
		run.commandExit = make(chan int, 1)
	}

	r.dialers[row.ID] = run
	r.mu.Unlock()
	if lookupErr != nil {
		d.updateOutpost(row.ID, run, bridge.StateRefused, "", fmt.Errorf("read connection terminals: %w", lookupErr))
		cancel()
		close(run.done)
		return run
	}
	dial := d.dialOutpost
	if row.Reverse() {
		dial = d.awaitReverseOutpost
	}
	if !d.life.Go("outpostDial:"+row.ID, func() { defer close(run.done); defer cancel(); dial(ctx, row, run) }) {
		cancel()
		close(run.done)
	}
	return run
}

func (d *Daemon) fleetPlatforms() []string {
	return append([]string{runtime.GOOS + "/" + runtime.GOARCH}, d.outpostPlatforms()...)
}

func (d *Daemon) knownOutpostPlatform(row store.Machine) string {
	r := &d.home.outposts
	r.mu.Lock()
	run := r.dialers[row.ID]
	var platform string
	if run != nil {
		platform = run.platform
	}
	r.mu.Unlock()
	return cmp.Or(platform, row.Platform)
}

func (d *Daemon) outpostPlatforms() []string {
	rows, err := d.store.ListOutposts()
	if err != nil {
		return nil
	}
	var outposts []string
	for _, row := range rows {
		if row.Reverse() {
			continue
		}
		if platform := d.knownOutpostPlatform(row); platform != "" && !slices.Contains(outposts, platform) {
			outposts = append(outposts, platform)
		}
	}
	slices.Sort(outposts)
	return outposts
}

func (d *Daemon) missingOutpostPlatforms(ctx context.Context, build bridge.Build, without []string, appMachine string) []string {
	if !d.enrollmentStatus().IsHome() {
		return nil
	}
	rows, err := d.store.ListOutposts()
	if err != nil {
		return nil
	}
	platforms := make([]string, len(rows))
	var wait sync.WaitGroup
	for i, row := range rows {
		if row.ID == appMachine || slices.Contains(without, row.ID) || slices.Contains(without, row.Name) || row.HostKey == "" || row.Reverse() {
			continue
		}
		if platform := d.knownOutpostPlatform(row); platform != "" {
			platforms[i] = platform
			continue
		}
		wait.Add(1)
		if !d.life.Go("probeOutpostPlatform:"+row.ID, func() {
			defer wait.Done()
			remote := d.outpostSSH(row)
			if err := remote.EnsureMaster(ctx); err != nil {
				return
			}
			probe, err := remote.Probe(ctx)
			if err != nil || probe.Platform == "" {
				return
			}
			d.noteOutpostPlatform(row.ID, probe.Platform)
			platforms[i] = probe.Platform
		}) {
			wait.Done()
		}
	}
	wait.Wait()
	var missing []string
	for _, platform := range platforms {
		if platform == "" || slices.Contains(missing, platform) {
			continue
		}
		if _, ok := d.heldOutpostBinaries(build, platform); !ok {
			missing = append(missing, platform)
		}
	}
	slices.Sort(missing)
	return missing
}

func (d *Daemon) noteOutpostPlatform(id, platform string) {
	if platform == "" {
		return
	}
	r := &d.home.outposts
	r.mu.Lock()
	run := r.dialers[id]
	changed := run == nil || run.platform != platform
	if run != nil {
		run.platform = platform
	}
	r.mu.Unlock()
	if changed {
		if err := d.store.SetOutpostPlatform(id, platform); err != nil {
			d.logf("outpost %s platform: %v", id, err)
		}
	}
}

func (d *Daemon) stopOutpostDial(id string) {
	r := &d.home.outposts
	r.mu.Lock()
	run := r.dialers[id]
	r.mu.Unlock()
	if run == nil {
		return
	}
	run.cancel()
	<-run.done
}

func (d *Daemon) updateOutpost(id string, run *outpostDial, state bridge.State, build string, err error) {
	r := &d.home.outposts
	r.mu.Lock()
	if r.dialers[id] != run {
		r.mu.Unlock()
		return
	}
	var sshError *outpostssh.Error
	connectable := errors.As(err, &sshError) && sshError.Connectable()
	changed := run.state != state || run.connectable != connectable
	run.connectable = connectable
	connected := changed && state == bridge.StateConnected
	if changed {
		run.state, run.since = state, time.Now().UTC().Format(time.RFC3339Nano)
	}
	if build != "" && run.build != build {
		run.build = build
		changed = true
	}
	if state == bridge.StateConnected && run.lastError != nil {
		run.lastError, run.lastErrorAt = nil, ""
		changed = true
	}
	if err != nil {
		if bridge.ErrorKind(err) != bridge.ErrorKind(run.lastError) {
			run.lastErrorAt = time.Now().UTC().Format(time.RFC3339Nano)
			changed = true
		}
		run.lastError = err
	}
	if changed {
		r.notifyChangedLocked()
	}
	r.mu.Unlock()
	if connected {
		d.life.Go("homeReturned", func() { d.homeReturned(id) })
	}
	if changed {
		d.publishFact(FactOutpostChanged, id, nil)
	}
	if connected {
		d.kickOutpostInboxes(id)
	}
	d.followRolledBackMove(id, err)
}

func (r *outpostsRuntime) notifyChangedLocked() {
	if r.changed != nil {
		close(r.changed)
		r.changed = nil
	}
}

func (d *Daemon) setOutpostSession(id string, run *outpostDial, session *bridgeSession) bool {
	d.monitors().outpostApplyMu.Lock()
	defer d.monitors().outpostApplyMu.Unlock()
	r := &d.home.outposts
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.dialers[id] != run {
		return false
	}
	if run.session != nil && run.session != session {
		run.session.Cancel()
	}
	run.session = session
	if session != nil && (run.state == bridge.StateLost || run.state == bridge.StateRefused) {
		run.state = bridge.StateConnecting
	}
	r.notifyChangedLocked()
	return true
}

func (d *Daemon) dialOutpost(ctx context.Context, row store.Machine, run *outpostDial) {
	if run.commandExit != nil {
		select {
		case <-ctx.Done():
			return
		case code := <-run.commandExit:
			if code != 0 && !waitOutpostRetry(ctx, bridge.RefusedRetryInterval) {
				return
			}
			if code == 0 {
				d.updateOutpost(row.ID, run, bridge.StateConnecting, "", nil)
			}
		}
	}
	var pendingPush *outpostPush
	rekeyed := false
	defer func() {
		if pendingPush != nil {
			d.finishOutpostPush(pendingPush, context.Canceled)
		}
	}()
	retryDelay := bridge.ReconnectInterval
	for ctx.Err() == nil {
		var pin *bridge.Pin
		if row.HostKey != "" {
			pin = &bridge.Pin{HostKey: row.HostKey, DaemonID: row.DaemonID}
		}

		push := pendingPush
		pendingPush = nil
		if push == nil && row.HostKey == "" {
			push = d.beginOutpostAdd(row, run.cancel)
		}
		var pipe net.Conn
		var err error
		if rekeyed {
			rekeyed = false
			remote := d.outpostSSH(row)
			if err = remote.EnsureMaster(ctx); err == nil {
				pipe, err = remote.Bridge(ctx)
			}
		} else {
			pipe, err = d.openOutpostPipe(ctx, row, push)
		}
		var conn *bridge.Conn
		var seen *bridge.Pin
		slot := &bridgeSessionSlot{}
		recorded := make(chan struct{})
		if err == nil {
			self := d.bridgeIdentity()
			self.Move = d.bridgeMoveState()
			conn, seen, err = bridge.Dial(ctx, bridge.DialConfig{Conn: pipe, Pin: pin, Self: self, Handlers: d.homeHandlers(slot), HandlersAfter: recorded, CheckHostKey: func(key string) *bridge.Refusal { return d.outpostConflict(row.ID, key, "", "") }})
		}

		floor, failed, stop, rekeyedAgain := d.outpostDialed(ctx, &row, run, push, pin, conn, slot, seen, err, recorded)
		if rekeyedAgain {
			pendingPush = push
			rekeyed = true
		}
		if stop {
			return
		}
		if !failed {
			retryDelay = bridge.ReconnectInterval
			continue
		}
		delay := max(floor, retryDelay)
		retryDelay = min(delay*2, maxOutpostRetryDelay)
		d.logf("outpost %s retrying in %s", row.ID, delay)
		if !waitOutpostRetry(ctx, delay) {
			return
		}
	}
}

func (d *Daemon) outpostDialed(ctx context.Context, row *store.Machine, run *outpostDial, push *outpostPush, pin *bridge.Pin, conn *bridge.Conn, slot *bridgeSessionSlot, seen *bridge.Pin, err error, recorded chan struct{}) (floor time.Duration, failed, stop, carryPush bool) {
	if ctx.Err() != nil {
		if push != nil {
			d.finishOutpostPush(push, ctx.Err())
		}
		if conn != nil {
			_ = conn.Close()
		}
		return 0, false, true, false
	}
	var buildRefusal *bridge.Refusal
	canPin := err == nil || errors.As(err, &buildRefusal) && buildRefusal.Reason == "build"
	peerMachineID := ""
	if conn != nil {
		peerMachineID = conn.Peer().MachineID
	} else if buildRefusal != nil && buildRefusal.Peer != nil {
		peerMachineID = buildRefusal.Peer.MachineID
	}
	rekeyedFrom := ""
	if canPin && seen != nil && seen.HostKey != "" && seen.DaemonID != "" && (pin == nil || seen.HostKey != pin.HostKey) {
		oldID := row.ID
		targetID := oldID
		if pin == nil && peerMachineID != "" {
			targetID = peerMachineID
		}
		var pinError error
		var rekey store.OutpostRekey
		if targetID == d.store.MachineID() {
			pinError = &bridge.Refusal{Reason: "self", Detail: fmt.Sprintf("%s is this machine's own daemon; add an outpost on another machine", row.Destination)}
		} else if conflict := d.outpostConflict(oldID, seen.HostKey, seen.DaemonID, targetID); conflict != nil {
			pinError = conflict
		} else {
			facts := []store.BusEvent{busFact(FactOutpostChanged, targetID)}
			if targetID != oldID {
				facts = append(facts, busFact(FactOutpostChanged, oldID))
			}
			rekey, pinError = d.store.PinOutpost(oldID, targetID, seen.HostKey, seen.DaemonID, facts...)
		}
		if pinError != nil {
			err = pinError
			if conn != nil {
				_ = conn.Close()
			}
			if _, isRefusal := errors.AsType[*bridge.Refusal](pinError); !isRefusal {
				if conflict := d.outpostConflict(oldID, seen.HostKey, seen.DaemonID, targetID); conflict != nil {
					err = conflict
				} else {
					err = fmt.Errorf("pin outpost %s (%s): %w", row.Name, row.Destination, err)
				}
			}
		} else {
			if targetID != oldID {
				rekeyedFrom = oldID
				d.rekeyOutpostRuntime(oldID, targetID, run)
				row.ID = targetID
			}
			row.HostKey, row.DaemonID = seen.HostKey, seen.DaemonID
			d.configureNotebookSync()
			d.announceCommitted()
			if targetID != oldID {
				d.announceOutpostRekey(rekey)
			}
		}
	}
	if rekeyedFrom != "" && !row.Reverse() {
		if err == nil {
			if conn != nil {
				_ = conn.Close()
			}
			_ = d.outpostSSH(store.Machine{ID: rekeyedFrom, Destination: row.Destination}).ExitMaster(ctx)
			return 0, false, false, true
		}
		_ = d.outpostSSH(store.Machine{ID: rekeyedFrom, Destination: row.Destination}).ExitMaster(ctx)
	}
	if err != nil {
		state := bridge.StateLost
		var refusal *bridge.Refusal
		build := ""
		var sshError *outpostssh.Error
		if errors.As(err, &sshError) && sshError.Connectable() {
			state, floor = bridge.StateRefused, bridge.RefusedRetryInterval
		}
		if errors.As(err, &refusal) {
			state, floor = bridge.StateRefused, bridge.RefusedRetryInterval
			if refusal.Peer != nil {
				build = refusal.Peer.Build.String()
			} else if refusal.Reason == "install" {
				build = "nothing installed"
			} else if refusal.Reason == "build" {
				build = "older build"
			}
		}
		d.coalesceSnapshots(func() {
			if push != nil {
				d.finishOutpostPush(push, err)
			}
			d.updateOutpost(row.ID, run, state, build, err)
		})
		d.logf("outpost %s %s: %v", row.ID, state, err)
		return floor, true, false, false
	}
	d.learnOutpostIdentity(row, conn.Peer())
	d.bridgeOutpost(ctx, row.ID, run, conn, slot, push, recorded)
	return 0, false, false, false
}

func (d *Daemon) learnOutpostIdentity(row *store.Machine, peer bridge.Identity) {
	changed, err := d.store.SetOutpostIdentity(row.ID, peer.Home, peer.ProjectsDirectory, busFact(FactOutpostChanged, row.ID))
	if err != nil {
		d.logf("outpost %s identity: %v", row.ID, err)
		return
	}
	if peer.Home != "" {
		row.Home = peer.Home
	}
	row.ProjectsDirectory = peer.ProjectsDirectory
	if changed {
		d.announceCommitted()
	}
}

func (d *Daemon) rekeyOutpostRuntime(oldID, newID string, run *outpostDial) {
	r := &d.home.outposts
	r.mu.Lock()
	if r.dialers[oldID] == run {
		delete(r.dialers, oldID)
		r.dialers[newID] = run
	}
	if push := r.pushes[oldID]; push != nil {
		delete(r.pushes, oldID)
		push.id = newID
		r.pushes[newID] = push
	}
	r.notifyChangedLocked()
	r.mu.Unlock()
	d.rekeyLiveDocsHost(oldID, newID)
	d.rekeyBlockDocsHost(oldID, newID)
}

func (d *Daemon) rekeyLiveDocsHost(oldID, newID string) {
	r := &d.liveDocs
	r.mu.Lock()
	var open []*liveDoc
	for _, ld := range r.byPath {
		if ld.closing {
			continue
		}
		if remote, ok := ld.backing.(remoteDocBacking); ok && remote.host == oldID {
			open = append(open, ld)
		}
	}
	var movedCollabs []string
	for key, entry := range r.collabs {
		if remote, ok := entry.backing.(remoteDocBacking); ok && remote.host == oldID {
			movedCollabs = append(movedCollabs, key)
		}
	}
	for _, oldKey := range movedCollabs {
		entry := r.collabs[oldKey]
		remote := entry.backing.(remoteDocBacking)
		remote.host = newID
		entry.backing = remote
		newKey := remote.Key()
		r.markCollabTouchedLocked(oldKey)
		r.markCollabTouchedLocked(newKey)
		delete(r.collabs, oldKey)
		r.collabs[newKey] = entry
	}
	r.mu.Unlock()
	for _, ld := range open {
		ld.post(func() {
			remote, ok := ld.backing.(remoteDocBacking)
			if !ok || remote.host != oldID {
				return
			}
			oldKey := remote.Key()
			remote.host = newID
			newKey := remote.Key()
			r.mu.Lock()
			if r.byPath[oldKey] == ld {
				delete(r.byPath, oldKey)
			}
			r.byPath[newKey] = ld
			ld.backing = remote
			r.mu.Unlock()
		})
	}
}

func (d *Daemon) rekeyBlockDocsHost(oldID, newID string) {
	d.blockDocs.mu.Lock()
	defer d.blockDocs.mu.Unlock()
	for _, bd := range d.blockDocs.byID {
		bd.mu.Lock()
		if remote, ok := bd.backing.(remoteDocBacking); ok && remote.host == oldID {
			oldMapKey := blockDocMapKey(bd.profileID, remote.Key())
			remote.host = newID
			bd.backing = remote
			if d.blockDocs.byKey[oldMapKey] == bd {
				delete(d.blockDocs.byKey, oldMapKey)
			}
			d.blockDocs.byKey[blockDocMapKey(bd.profileID, remote.Key())] = bd
		}
		bd.mu.Unlock()
	}
}

func (d *Daemon) announceOutpostRekey(rekey store.OutpostRekey) {
	if rekey.Sessions {
		d.projectSessionsUpdated()
	}
	if rekey.Asks {
		d.projectAsks()
	}
	if rekey.Settings {
		d.projectSettingsUpdated("")
	}
	if rekey.GardenBeds {
		d.projectGardenBeds()
	}
	if rekey.GardenDispatches {
		d.projectGardenSeeds()
	}
	for _, profileID := range rekey.DesktopProfiles {
		d.publishArrangementChanged(profileID)
	}
}

func (d *Daemon) bridgeOutpost(ctx context.Context, id string, run *outpostDial, conn *bridge.Conn, slot *bridgeSessionSlot, push *outpostPush, recorded chan<- struct{}) {
	session := newBridgeSession(&d.life, ctx, conn, id)
	defer func() {
		if push != nil {
			err := conn.Err()
			if err == nil {
				err = fmt.Errorf("bridge closed before first pairing completed")
			}
			d.finishOutpostPush(push, err)
		}
	}()
	defer func() { d.logf("outpost %s bridge closed: largest heartbeat gap %s", id, conn.MaxHeartbeatGap()) }()
	defer session.Close()
	pausepoint.At(pausepoint.OutpostBridgeDialed)
	if !d.setOutpostSession(id, run, session) {
		return
	}
	slot.Set(session)
	close(recorded)
	defer d.setOutpostSession(id, run, nil)
	session.Start("tileDocuments:"+id, func(ctx context.Context) { d.keepTileDocumentsWatched(ctx, id, conn) })
	session.Start("notebookFolders:"+id, func(ctx context.Context) {
		d.pushNotebookFolders(ctx, conn, func() {
			session.Start("notebookStream:"+id, func(ctx context.Context) { d.keepNotebookStream(ctx, conn) })
		})
	})
	session.Start("notebookVerdicts:"+id, func(ctx context.Context) { d.pushNotebookVerdicts(ctx, run, conn) })
	if !session.Start("outpostCopy:"+id, func(ctx context.Context) {
		defer func() {
			session.Cancel()
			_ = conn.Close()
		}()
		d.syncOutpost(ctx, id, conn)
	}) {
		return
	}
	for state := range conn.States() {
		if ctx.Err() != nil {
			return
		}
		var err error
		if state == bridge.StateLost {
			err = conn.Err()
		}
		d.updateOutpost(id, run, state, conn.Peer().Build.String(), err)
		if state == bridge.StateConnected && push != nil {
			d.finishOutpostPush(push, nil)
			push = nil
		}
	}
}

func (d *Daemon) syncOutpost(ctx context.Context, id string, conn *bridge.Conn) {
	if !d.home.WaitActive(ctx) {
		return
	}
	if err := d.store.Home().RequeueOutpostCopy(id); err != nil {
		d.logf("outpost %s requeue copy: %v", id, err)
		return
	}
	for {
		if !d.home.WaitActive(ctx) {
			return
		}
		sent, err := d.sendOutpostCopyBatch(ctx, id, conn)
		if err != nil {
			d.logf("outpost %s initial copy: %v", id, err)
			return
		}
		if !sent {
			break
		}
	}
	if !d.home.WaitActive(ctx) {
		return
	}
	if err := d.recoverOutpost(ctx, id, conn); err != nil {
		d.logf("outpost %s recovery: %v", id, err)
		return
	}
	d.kickAskTerminalSettling()
	d.kickMoveCheckTerminalSettling()
	d.kickOutpostInboxes(id)
	d.home.Spawn(d, "reviveOutpostAgents:"+id, func(homeCtx context.Context) { d.reviveRecoverableAgents(homeCtx, id) })
	theme := d.currentTerminalTheme()
	if err := conn.Call(ctx, bridgeCall, protocol.TerminalThemeMessage{Cmd: protocol.CmdTerminalTheme, Host: id, Foreground: theme.Foreground, Background: theme.Background, Cursor: theme.Cursor, AnsiPalette: theme.ANSIPalette[:]}, nil); err != nil {
		d.logf("outpost %s theme: %v", id, err)
	}
	d.sendOutpostCopy(ctx, id, conn)
}

func waitOutpostRetry(ctx context.Context, delay time.Duration) bool {
	timer := stepclock.NewTimer(bridge.RetryTimer, delay)
	defer timer.Stop()
	select {
	case <-ctx.Done():
		return false
	case <-timer.C():
		return true
	}
}

func (d *Daemon) outpostConflict(id, hostKey, daemonID, machineID string) *bridge.Refusal {
	rows, err := d.store.ListOutposts()
	if err != nil {
		return &bridge.Refusal{Reason: "identity", Detail: fmt.Sprintf("cannot check outpost identity against saved pins: %v", err)}
	}
	for _, row := range rows {
		if row.ID != id && (hostKey != "" && row.HostKey == hostKey || daemonID != "" && row.DaemonID == daemonID || machineID != "" && row.ID == machineID) {
			return &bridge.Refusal{Reason: "duplicate", Detail: fmt.Sprintf("same outpost as %s (%s), daemon %s; remove one of these outpost rows", row.Name, row.Destination, row.DaemonID)}
		}
	}
	return nil
}

func (d *Daemon) outpostSSH(row store.Machine) outpostRemote {
	if d.home.outposts.remote != nil {
		return d.home.outposts.remote(row)
	}
	return outpostssh.For(row.Destination, outpostssh.ControlPath(config.InstanceLabel(), row.ID), config.InstanceLabel())
}
func (d *Daemon) openOutpostPipe(ctx context.Context, row store.Machine, push *outpostPush) (net.Conn, error) {
	remote, err := d.prepareOutpost(ctx, row, push, false)
	if err != nil {
		return nil, err
	}
	return remote.Bridge(ctx)
}
func validateOutpostDestination(destination string) error {
	if strings.TrimSpace(destination) != destination || destination == "" || strings.HasPrefix(destination, "-") || strings.ContainsAny(destination, "\r\n\x00") {
		return fmt.Errorf("ssh destination must be nonempty, must not start with a dash, and must not contain surrounding whitespace or control characters")
	}
	return nil
}
