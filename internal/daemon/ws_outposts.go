package daemon

import (
	"context"
	"errors"
	"fmt"
	"strings"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/outpostssh"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

func (d *Daemon) changeOutpost(action, id, name, address string) error {
	r := &d.home.outposts
	r.actions.Lock()
	defer r.actions.Unlock()
	if refusal := d.home.Refusal(fmt.Sprintf("this machine is an outpost; %s an outpost at its home", action)); refusal != "" {
		return protocol.Refuse(protocol.RefusalWrongState, "%s", refusal)
	}
	if action == "add" {
		name = strings.TrimSpace(name)
		if name == "" {
			name = address
		}
		if err := d.refuseMachineNameTaken(name); err != nil {
			return fmt.Errorf("%w; choose another name", err)
		}
		if err := validateOutpostDestination(address); err != nil {
			return err
		}
		row, err := d.store.AddOutpost(name, address, func(id string) store.BusEvent {
			return busFact(FactOutpostChanged, id)
		})
		if err != nil {
			return fmt.Errorf("add outpost %s (%s): %w", name, address, err)
		}
		d.startOutpostDial(row)
		d.announceCommitted()
		return nil
	}
	rows, err := d.store.ListOutposts()
	if err != nil {
		return err
	}
	var row *store.Machine
	for i := range rows {
		if rows[i].ID == id {
			row = &rows[i]
			break
		}
	}
	if row == nil {
		return fmt.Errorf("outpost %q does not exist", id)
	}
	if action == "repair" && row.Reverse() {
		return refuseReverse(*row, "re-pair")
	}
	if action == "remove" {
		d.closeOutpostCommand(id)
		for _, session := range d.store.List("") {
			if protocol.Deref(session.Host) != id {
				continue
			}
			pausepoint.At(pausepoint.OutpostRemoveClosingSession)
			closed := store.SessionClose{By: who.Attn(), Reason: "outpost removed"}
			closing, err := d.beginSessionCloseOrAbandon(session.ID, closed)
			if err != nil {
				return err
			}
			if done := d.finishSessionClose(session.ID, closing); done != nil {
				<-done
				d.store.ClearSessionIntentionalClose(session.ID)
			}
		}
	}
	var removeError error
	d.cancelOutpostUpdate(id)
	d.stopOutpostDial(id)
	if action == "remove" && row.Reverse() {
		d.forgetReverseArrivals(id)
		err = d.store.DeleteOutpost(id, busFact(FactOutpostChanged, id))
	} else if action == "remove" {
		remote := d.outpostSSH(*row)
		r.mu.Lock()
		run := r.dialers[id]
		var refusal *bridge.Refusal
		duplicate := run != nil && errors.As(run.lastError, &refusal) && refusal.Reason == "duplicate"
		r.mu.Unlock()
		if !duplicate {
			ctx, cancel := context.WithTimeout(d.life.Context(), bridge.AnswerWithin)
			if err := remote.Remove(ctx, d.enrollmentHome()); err != nil {
				instance := config.InstanceLabel()
				path := remote.InstallPath()
				removeError = fmt.Errorf("removed %s from this home, but could not stop it over ssh: %v; its daemon and shells may still be running; on %s run ATTN_INSTANCE=%s %s enrollment leave && ATTN_INSTANCE=%s %s daemon stop", row.Name, err, row.Destination, instance, path, instance, path)
			}
			cancel()
		}
		if exitErr := remote.ExitMaster(d.life.Context()); exitErr != nil {
			d.logf("stop removed outpost master: %v", exitErr)
		}
		err = d.store.DeleteOutpost(id, busFact(FactOutpostChanged, id))
	} else {
		err = d.store.ClearOutpostPins(id, busFact(FactOutpostChanged, id))
	}
	if err != nil {
		d.startOutpostDial(*row)
		return err
	}
	if action == "repair" {
		row.HostKey, row.DaemonID = "", ""
		d.startOutpostDial(*row)
	} else {
		r.mu.Lock()
		delete(r.dialers, id)
		r.notifyChangedLocked()
		r.mu.Unlock()
	}
	d.configureNotebookSync()
	if action == "remove" {
		d.forgetNotebookSyncPeer(row.DaemonID)
	}
	d.announceCommitted()
	return removeError
}

func (d *Daemon) handleOutpostCommand(client *wsClient, action, id, name, address string) {
	d.life.Go("outpostCommand", func() {
		if err := d.changeOutpost(action, id, name, address); err != nil {
			d.sendCommandError(client, action+"_outpost", err.Error())
		}
	})
}

func (d *Daemon) outpostsUpdatedMessage() *protocol.OutpostsUpdatedMessage {
	message := &protocol.OutpostsUpdatedMessage{Event: protocol.EventOutpostsUpdated, Outposts: []protocol.OutpostInfo{}}
	self, err := d.store.SelfMachine()
	if err != nil {
		d.logf("outposts snapshot: %v", err)
		return message
	}
	message.HomeName = protocol.Ptr(self.Name)
	if len(self.Groups) > 0 {
		message.HomeGroups = self.Groups
	}
	rows, err := d.store.ListOutposts()
	if err != nil {
		d.logf("outposts snapshot: %v", err)
		return message
	}
	home := d.enrollmentStatus().IsHome()
	r := &d.home.outposts
	r.mu.Lock()
	defer r.mu.Unlock()
	for _, row := range rows {
		info := protocol.OutpostInfo{ID: row.ID, Name: row.Name, Destination: row.Destination, State: protocol.OutpostStateConnecting, StateSince: row.AddedAt}
		if row.Home != "" {
			info.Home = protocol.Ptr(row.Home)
		}
		if row.ProjectsDirectory != "" {
			info.ProjectsDirectory = protocol.Ptr(row.ProjectsDirectory)
		}
		if len(row.Groups) > 0 {
			info.Groups = row.Groups
		}
		if row.Reverse() {
			info.DialsHome = protocol.Ptr(true)
		}
		if row.DaemonID != "" {
			info.DaemonID = protocol.Ptr(row.DaemonID)
			info.HostKeyFingerprint = protocol.Ptr((bridge.Pin{HostKey: row.HostKey}).Fingerprint())
		}
		if push := r.pushes[row.ID]; push != nil && push.state.Phase != "" {
			state := push.state
			info.Update = &state
		}
		run := r.dialers[row.ID]
		_, info.Reach = outpostReach(home, run)
		if run != nil {
			if run.connectable {
				info.Connectable = protocol.Ptr(true)
			}
			info.Notebook = run.notebook
			info.State = protocol.OutpostState(run.state)
			info.StateSince = run.since
			if run.build != "" {
				info.Build = protocol.Ptr(run.build)
			}
			if run.hostMissing {
				info.HostMissing = protocol.Ptr(true)
			}
			if run.lastError != nil {
				detail := run.lastError.Error()
				var refusal *bridge.Refusal
				var sshError *outpostssh.Error
				if !errors.As(run.lastError, &refusal) && errors.As(run.lastError, &sshError) {
					detail = sshError.Stderr
				}
				info.LastError = protocol.Ptr(detail)
				info.LastErrorAt = protocol.Ptr(run.lastErrorAt)
			}
		}
		if !home {
			info.State = protocol.OutpostStateLost
		}
		message.Outposts = append(message.Outposts, info)
	}
	return message
}

func (d *Daemon) projectOutpostsUpdated() {
	d.projectSnapshot(protocol.EventOutpostsUpdated, func() {
		message := d.outpostsUpdatedMessage()
		pausepoint.At(pausepoint.OutpostsListBuilt)
		d.wsHub.PublishGlobal(message)
	})
}
