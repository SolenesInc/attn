package daemon

import (
	"context"
	"encoding/json"
	"fmt"
	"slices"
	"time"

	"github.com/victorarias/attn/internal/harness"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/enrollment"
	"github.com/victorarias/attn/internal/jobs"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/ptybackend"
	"github.com/victorarias/attn/internal/stepclock"
)

const bridgeCallCopy = "copy"

const OutpostCopyRetryTimer stepclock.Name = "outpost-copy-retry"

func (d *Daemon) sendOutpostCopy(ctx context.Context, host string, conn *bridge.Conn) {
	var retry time.Duration
	again := d.clock.NewTimer(OutpostCopyRetryTimer, time.Hour)
	again.Stop()
	defer again.Stop()
	for {
		if !d.home.WaitActive(ctx) {
			return
		}
		homeCtx, cancelHome, ok := d.home.DeriveContext(ctx)
		if !ok {
			continue
		}
		changed := d.store.Home().OutboxChanged()
		sent, err := d.sendOutpostCopyBatch(homeCtx, host, conn)
		cancelHome()
		if sent && err == nil {
			retry = 0
			continue
		}
		again.Stop()
		if err != nil {
			if ctx.Err() != nil {
				return
			}
			if !d.home.Active() {
				retry = 0
				continue
			}
			if retry == 0 {
				retry = jobs.DefaultBackoffBase
			} else {
				retry = min(retry*2, jobs.DefaultBackoffCap)
			}
			d.logf("outpost %s copy: %v; sending again in %s", host, err, retry)
			again.Reset(retry)
		}
		select {
		case <-changed:
		case <-again.C():
		case <-conn.Done():
			return
		case <-ctx.Done():
			return
		}
	}
}

func (d *Daemon) sendOutpostCopyBatch(ctx context.Context, host string, conn *bridge.Conn) (bool, error) {
	batch, err := d.store.Home().OutboxBatch(host, bridge.MaxCallRequest)
	if err != nil || len(batch.IDs) == 0 {
		return false, err
	}
	if carriesSession(batch.Rows) {
		pausepoint.At(pausepoint.OutboxSessionRead)
	}
	if err := conn.Call(ctx, bridgeCallCopy, batch.Rows, nil); err != nil {
		return false, err
	}
	return true, d.store.Home().AckOutbox(batch.IDs)
}

func carriesSession(rows []protocol.CopyRow) bool {
	return slices.ContainsFunc(rows, func(row protocol.CopyRow) bool { return row.Table == protocol.CopyTableSessions })
}

func (d *Daemon) outpostHandlers() bridge.Handlers {
	handlers := d.outpostCopyHandlers()
	for kind, handle := range d.homeMoveHandlers() {
		handlers[kind] = handle
	}
	return handlers
}

func (d *Daemon) outpostCopyHandlers() bridge.Handlers {
	order := &terminalOrder{}
	return bridge.Handlers{
		notebookChannel: func(conn *bridge.Conn, incoming bridge.NewChannel) {
			d.serveOutpostChannel(conn, incoming, "notebookStream", func(ctx context.Context, session *bridgeSession) {
				d.configureNotebookSync()
				d.startNotebookSyncReports(session)
				d.serveNotebookSync(ctx, conn, incoming)
			})
		},
		fileChannel:         d.fileBridgeHandler,
		forgetFilesCall:     d.forgetFilesBridgeHandler,
		bridgeCall:          d.callBridgeHandler(order, nil),
		bridge.InputChannel: d.inputBridgeHandler(order),
		bridgeCallRecovery: func(conn *bridge.Conn, incoming bridge.NewChannel) {
			d.serveOutpostChannel(conn, incoming, "reportOutpostMachine", func(ctx context.Context, _ *bridgeSession) {
				bridge.AnswerContext(ctx, incoming, func(_ context.Context, _ []byte) (any, error) {
					if err := d.awaitRecovered(); err != nil {
						return nil, err
					}
					return d.outpostMachineReport(), nil
				})
			})
		},
		bridge.AttachChannel: func(conn *bridge.Conn, incoming bridge.NewChannel) {
			d.serveOutpostChannel(conn, incoming, "bridgeAttach", func(ctx context.Context, _ *bridgeSession) {
				if err := conn.ServeAttach(ctx, incoming, func(req bridge.AttachRequest) (ptybackend.AttachInfo, ptybackend.Stream, error) {
					if err := d.awaitRecovered(); err != nil {
						return ptybackend.AttachInfo{}, nil, err
					}
					info, stream, err := d.ptyBackend.Attach(ctx, req.Terminal, req.Subscriber, req.Options)
					if err != nil {
						return info, nil, err
					}
					return info, d.watchTerminalStream(req.Terminal, stream), nil
				}); err != nil {
					d.logf("outpost attach: %v", err)
				}
			})
		},
		bridge.CourierChannel: d.courierBridgeHandler,
		bridgeCallCopy: func(home *bridge.Conn, incoming bridge.NewChannel) {
			d.serveOutpostChannel(home, incoming, "applyCopy", func(ctx context.Context, _ *bridgeSession) {
				bridge.AnswerContext(ctx, incoming, func(callCtx context.Context, request []byte) (any, error) {
					return d.applyCopyCall(callCtx, home.Peer().HomeID, request)
				})
			})
		},
	}
}

func (d *Daemon) awaitRecovered() error {
	select {
	case <-d.recoverySettledSignal():
		return nil
	case <-d.life.Done():
		return errDaemonStopping
	}
}

func (d *Daemon) applyCopyCall(ctx context.Context, home string, request []byte) (any, error) {
	var rows []protocol.CopyRow
	if err := json.Unmarshal(request, &rows); err != nil {
		return nil, fmt.Errorf("decode copy batch: %w", err)
	}
	if err := d.applyOutpostCopy(ctx, home, rows); err != nil {
		return nil, err
	}
	d.pruneRuntimesWithoutSession(d.life.Context())
	if carriesSession(rows) {
		pausepoint.At(pausepoint.OutboxSessionApplied)
	}
	if slices.ContainsFunc(rows, func(row protocol.CopyRow) bool { return row.Table == protocol.CopyTableApprovalRules }) {
		pausepoint.At(pausepoint.OutboxApprovalRulesApplied)
	}
	pausepoint.At(pausepoint.CopyBatchApplied)
	return nil, nil
}

func (d *Daemon) applyOutpostCopy(ctx context.Context, home string, rows []protocol.CopyRow) error {
	return d.applyOutpostCopyForLaunch(ctx, home, rows, "")
}

func (d *Daemon) applyOutpostCopyForLaunch(ctx context.Context, home string, rows []protocol.CopyRow, launching protocol.SessionID) error {
	released := make(map[string]string)
	for _, row := range rows {
		if row.Table == protocol.CopyTableSessions && row.Columns == nil {
			if session := d.store.Get(protocol.SessionID(row.Key)); session != nil && d.lifetime(session.ID) == harness.InServer {
				released[session.ProfileID] = session.Agent
			}
		}
	}
	var copiedSettings []string
	for _, row := range rows {
		if row.Table == protocol.CopyTableSettings {
			copiedSettings = append(copiedSettings, row.Key)
		}
	}
	var before map[string]string
	if len(copiedSettings) > 0 {
		before = d.settingValues()
	}
	if err := d.store.Mirror().ApplyCopy(ctx, home, rows); err != nil {
		return err
	}
	if before != nil {
		d.refreshChangedSettings(before, copiedSettings...)
	}
	d.replayPendingConversations()
	d.bindMonitorTerminalsSkipping(launching)
	for profile, agent := range released {
		d.life.Go("linkReleasedAfterCopy", func() { d.released(agent, profile) })
	}
	return nil
}

func (d *Daemon) dropStaleCopy() error {
	return d.refreshEnrollment(true)
}

func (d *Daemon) dropStaleCopyBeforeStart() error {
	return d.refreshEnrollment(false)
}

func (d *Daemon) refreshEnrollment(configureBrout bool) error {
	released := make(map[string]string)
	for _, session := range d.store.List("") {
		if d.copiedSession(session.ID) && d.lifetime(session.ID) == harness.InServer {
			released[session.ProfileID] = session.Agent
		}
	}
	before := d.settingValues()
	d.outpost.mu.Lock()
	status, err := enrollment.Load(d.dataRoot)
	if err == nil && !status.AwaitsHomeID() && status.MachineID != d.store.Machine().MachineID() {
		status, err = enrollment.RecordMachineID(d.dataRoot, d.store.Machine().MachineID())
	}
	if err == nil {
		d.installEnrollmentLocked(status)
	}
	d.outpost.mu.Unlock()
	if err != nil {
		return err
	}
	if record, ok := d.readSharedBuild(); ok && record.HomeID != status.HomeID {
		d.forgetSharedBuild()
	}
	if status.Adopting() {
		if err := d.adoptHomeID(status); err != nil {
			return err
		}
	}
	d.configureHomeDial()
	home := status.CopiedFrom()
	if session := d.homeBridgeSession(); session != nil && (home == "" || session.Conn().Peer().HomeID != home) {
		session.Close()
	}
	if err := d.store.Mirror().DropCopyNotFrom(home); err != nil {
		return err
	}
	d.refreshChangedSettings(before)
	d.pruneRuntimesWithoutSession(d.life.Context())
	for profile, agent := range released {
		d.life.Go("linkReleasedAfterEnrollment", func() { d.released(agent, profile) })
	}
	if err := d.dropNotebookSyncFromOtherHome(d.notebookHome(status)); err != nil {
		return err
	}
	d.home.ApplyEnrollment(d, homeReconcile{configureBrout: configureBrout, configureNotebookSync: true})
	return nil
}

func (d *Daemon) homeBridgeSession() *bridgeSession {
	r := &d.outpost
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.listener == nil || !r.listener.session.Active() {
		return nil
	}
	return r.listener.session
}

func (d *Daemon) homeBridge() *bridge.Conn {
	if session := d.homeBridgeSession(); session != nil {
		return session.Conn()
	}
	return nil
}
