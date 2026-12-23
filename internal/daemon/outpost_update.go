package daemon

import (
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"time"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/buildinfo"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/outpostbuild"
	"github.com/victorarias/attn/internal/outpostssh"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/store"
)

type outpostPush struct {
	id            string
	cancel        context.CancelFunc
	done          chan struct{}
	state         protocol.OutpostUpdate
	started       time.Time
	running       bool
	installFailed bool
}

func (d *Daemon) registerOutpostCommands(commands *commandRegistry) {
	onApp(commands, protocol.CmdAddOutpost, besideClient, servedInRecovery, func(client *wsClient, msg *protocol.AddOutpostMessage) {
		d.handleOutpostCommand(client, "add", "", msg.Name, msg.Destination)
	})
	onApp(commands, protocol.CmdRemoveOutpost, besideClient, servedInRecovery, func(client *wsClient, msg *protocol.RemoveOutpostMessage) {
		d.handleOutpostCommand(client, "remove", msg.ID, "", "")
	})
	onApp(commands, protocol.CmdRepairOutpost, besideClient, servedInRecovery, func(client *wsClient, msg *protocol.RepairOutpostMessage) {
		d.handleOutpostCommand(client, "repair", msg.ID, "", "")
	})
	onApp(commands, protocol.CmdConnectOutpostInTerminal, besideClient, refusedInRecovery, d.handleConnectOutpostInTerminal)
	onApp(commands, protocol.CmdUpdateOutpost, holdsClientThenQueues, servedInRecovery, func(client *wsClient, msg *protocol.UpdateOutpostMessage) {
		d.handleUpdateOutpost(client, msg.ID)
	})
}

func (d *Daemon) handleUpdateOutpost(client *wsClient, id string) {
	r := &d.home.outposts
	r.actions.Lock()
	defer r.actions.Unlock()
	if refusal := d.home.Refusal("this machine is an outpost; update an outpost at its home"); refusal != "" {
		d.sendCommandError(client, protocol.CmdUpdateOutpost, refusal)
		return
	}
	row, err := d.machineByID(id)
	if err == nil && row.Reverse() {
		err = refuseReverse(row, "update")
	}
	if err != nil {
		d.sendCommandError(client, protocol.CmdUpdateOutpost, err.Error())
		return
	}
	r.mu.Lock()
	running := r.pushes[row.ID]
	if running != nil && !running.running {
		running = nil
	}
	joined := running != nil && (running.state.Phase == "" || running.state.Phase == protocol.OutpostUpdatePhaseDone || running.state.Phase == protocol.OutpostUpdatePhaseFailed)
	if joined {
		running.state = protocol.OutpostUpdate{Phase: protocol.OutpostUpdatePhaseConnecting}
	}
	r.mu.Unlock()
	if joined {
		d.publishFact(FactOutpostChanged, row.ID, nil)
	}
	if running != nil {
		return
	}
	if row.HostKey == "" {
		d.stopOutpostDial(row.ID)
		row, err = d.machineByID(row.ID)
		if err != nil {
			d.sendCommandError(client, protocol.CmdUpdateOutpost, err.Error())
			return
		}
	}
	d.startOutpostInstall(row)
}

func (d *Daemon) startOutpostInstall(row store.Machine) {
	r := &d.home.outposts
	r.mu.Lock()
	if r.pushes == nil {
		r.pushes = make(map[string]*outpostPush)
	}
	if current := r.pushes[row.ID]; current != nil && current.running {
		r.mu.Unlock()
		return
	}
	ctx, cancel := context.WithCancel(d.life.Context())
	push := &outpostPush{id: row.ID, cancel: cancel, done: make(chan struct{}), running: true, started: time.Now()}
	r.pushes[row.ID] = push
	r.mu.Unlock()
	d.setOutpostUpdate(push, string(protocol.OutpostUpdatePhaseConnecting), nil)
	if !d.life.Go("installOutpost:"+row.ID, func() {
		defer cancel()
		d.finishOutpostPush(push, d.pushOutpost(ctx, row, push))
	}) {
		cancel()
		close(push.done)
	}
}

func (d *Daemon) setOutpostUpdate(push *outpostPush, phase string, failure error) {
	outcome, cause := "", ""
	if failure != nil {
		outcome, cause = failure.Error(), outpostbuild.Cause(failure)
	}
	r := &d.home.outposts
	r.mu.Lock()
	id := push.id
	current := r.pushes[id] == push
	changed := push.state.Phase != protocol.OutpostUpdatePhase(phase) || protocol.Deref(push.state.Outcome) != outcome
	push.state = protocol.OutpostUpdate{Phase: protocol.OutpostUpdatePhase(phase)}
	if outcome != "" {
		push.state.Outcome = protocol.Ptr(outcome)
	}
	if cause != "" {
		push.state.Cause = protocol.Ptr(cause)
	}
	r.mu.Unlock()
	if current && changed {
		reached := phase
		if outcome != "" {
			reached += ": " + outcome
		}
		d.logf("outpost %s update: %s after %s", id, reached, time.Since(push.started).Round(time.Millisecond))
		d.publishFact(FactOutpostChanged, id, nil)
	}
}

func (d *Daemon) beginOutpostAdd(row store.Machine, cancel context.CancelFunc) *outpostPush {
	r := &d.home.outposts
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.pushes == nil {
		r.pushes = make(map[string]*outpostPush)
	}
	current := r.pushes[row.ID]
	if current != nil && (current.running || current.installFailed) {
		return nil
	}
	push := &outpostPush{id: row.ID, cancel: cancel, done: make(chan struct{}), running: true, started: time.Now()}
	if current != nil {
		push.state = current.state
	}
	r.pushes[row.ID] = push
	return push
}

func (d *Daemon) finishOutpostPush(push *outpostPush, err error) {
	r := &d.home.outposts
	r.mu.Lock()
	push.running = false
	r.mu.Unlock()
	phase := "done"
	if err != nil {
		phase = "failed"
	}
	d.setOutpostUpdate(push, phase, err)
	close(push.done)
}

func (d *Daemon) prepareOutpost(ctx context.Context, row store.Machine, push *outpostPush, force bool) (*outpostssh.Client, error) {
	remote := d.outpostSSH(row)
	if err := remote.EnsureMaster(ctx); err != nil {
		return nil, err
	}
	probe, err := remote.Probe(ctx)
	if err != nil {
		var sshError *outpostssh.Error
		if errors.As(err, &sshError) {
			return nil, err
		}
		return nil, &bridge.Refusal{Reason: "platform", Detail: err.Error()}
	}
	d.noteOutpostPlatform(row.ID, probe.Platform)
	if err := probe.Enrollment.CheckHome(d.enrollmentHome()); err != nil {
		return nil, &bridge.Refusal{Reason: "home", Detail: err.Error()}
	}
	different := probe.Build == nil || *probe.Build != d.bridgeIdentity().Build
	hostMissing := !different && probe.HostMissing
	d.noteOutpostHostMissing(row.ID, hostMissing)
	if push != nil && (force || different || hostMissing) {
		if err := d.installOutpost(ctx, remote, probe, func(phase string) { d.setOutpostUpdate(push, phase, nil) }); err != nil {
			d.home.outposts.mu.Lock()
			push.installFailed = true
			d.home.outposts.mu.Unlock()
			found := "nothing installed"
			var peer *bridge.Identity
			if probe.Build != nil {
				found = probe.Build.String()
				peer = &bridge.Identity{Build: *probe.Build}
			}
			return nil, &bridge.Refusal{Peer: peer, Reason: "install", Detail: fmt.Sprintf("%s; install failed: %v", found, err), Err: err}
		}
		d.noteOutpostHostMissing(row.ID, false)
		d.setOutpostUpdate(push, "restarting", nil)
	} else if different {
		if probe.Build == nil {
			return nil, &bridge.Refusal{Reason: "install", Detail: "nothing installed; choose Update in Settings → Machines at the home to install at " + remote.InstallPath()}
		}
		return nil, &bridge.Refusal{Peer: &bridge.Identity{Build: *probe.Build}, Reason: "build", Detail: fmt.Sprintf("outpost runs build %s; home runs %s; choose Update in Settings → Machines at the home", *probe.Build, d.bridgeIdentity().Build)}
	}
	return remote, nil
}

func (d *Daemon) noteOutpostHostMissing(id string, missing bool) {
	r := &d.home.outposts
	r.mu.Lock()
	run := r.dialers[id]
	changed := run != nil && run.hostMissing != missing
	if changed {
		run.hostMissing = missing
	}
	r.mu.Unlock()
	if changed {
		d.publishFact(FactOutpostChanged, id, nil)
	}
}

func (d *Daemon) pushOutpost(ctx context.Context, row store.Machine, push *outpostPush) error {
	if _, err := d.prepareOutpost(ctx, row, push, true); err != nil {
		if row.HostKey == "" && ctx.Err() == nil {
			d.startOutpostDial(row)
		}
		return err
	}
	if err := ctx.Err(); err != nil {
		return err
	}
	return d.reconnectOutpostOnHomeBuild(ctx, row)
}

func (d *Daemon) reconnectOutpostOnHomeBuild(ctx context.Context, row store.Machine) error {
	self := d.bridgeIdentity().Build
	d.stopOutpostDial(row.ID)
	run := d.startOutpostDial(row)
	wait := stepclock.NewTimer(OutpostRejoinTimer, rejoinOnNewBuild)
	defer wait.Stop()
	for {
		r := &d.home.outposts
		r.mu.Lock()
		connected := run.state == bridge.StateConnected && run.build == self.String()
		if r.changed == nil {
			r.changed = make(chan struct{})
		}
		changed := r.changed
		r.mu.Unlock()
		if connected {
			return nil
		}
		select {
		case <-changed:
		case <-ctx.Done():
			return ctx.Err()
		case <-wait.C():
			return fmt.Errorf("outpost did not reconnect on home build %s within %s", self, rejoinOnNewBuild)
		}
	}
}

func (d *Daemon) heldOutpostBinaries(build bridge.Build, platform string) (outpostbuild.Binaries, bool) {
	if config.Instance() != "" || os.Getenv("ATTN_HARNESS_DATA_DIR") != "" {
		attn := os.Getenv("ATTN_HARNESS_OUTPOST_BINARY")
		if attn != "" {
			return outpostbuild.Binaries{Attn: attn, Attnd: filepath.Join(filepath.Dir(attn), "attnd"), Host: os.Getenv("ATTN_HARNESS_OUTPOST_HOST_BINARY")}, true
		}
	}
	return outpostbuild.Cached(outpostBuildCache(), build, platform)
}

func outpostBuildCache() string { return filepath.Join(config.DataDir(), "outpost-builds") }

func (d *Daemon) outpostBinaries(ctx context.Context, build bridge.Build, platform string, phase func(string)) (outpostbuild.Binaries, error) {
	if held, ok := d.heldOutpostBinaries(build, platform); ok {
		return held, nil
	}
	cache := outpostBuildCache()
	if source, ok := outpostbuild.SourceOf(config.DataDir(), build); ok && source.MachineID != d.store.MachineID() {
		return d.sourceBinaries(ctx, cache, source, platform, phase)
	}
	return outpostbuild.Acquire(ctx, outpostbuild.Request{Build: build, Channel: buildinfo.Channel, Repository: buildinfo.RepositoryPath, ReleaseSource: buildinfo.ReleaseSource, Cache: cache, Platform: platform}, phase)
}

func (d *Daemon) installOutpost(ctx context.Context, remote *outpostssh.Client, probe outpostssh.Probe, phase func(string)) error {
	self := d.bridgeIdentity().Build
	binaries, err := d.outpostBinaries(ctx, self, probe.Platform, phase)
	if err != nil {
		return err
	}
	if err := remote.Stage(ctx, binaries, self, phase); err != nil {
		return err
	}
	if err := remote.Switch(ctx, binaries, self, false, nil); err != nil {
		return err
	}
	ensureWontRestartTheDaemon := probe.Build != nil && *probe.Build == self
	if ensureWontRestartTheDaemon {
		return remote.StopDaemon(ctx)
	}
	return nil
}

func (d *Daemon) cancelOutpostUpdate(id string) {
	r := &d.home.outposts
	r.mu.Lock()
	push := r.pushes[id]
	if push != nil {
		push.cancel()
		delete(r.pushes, id)
	}
	r.mu.Unlock()
	if push != nil {
		<-push.done
	}
}
