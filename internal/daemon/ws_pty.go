package daemon

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"path/filepath"
	"regexp"
	"strings"
	"sync"
	"sync/atomic"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/daemon/internal/checkout"
	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/ptybackend"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/store"
)

var wsSubscriberCounter atomic.Int64

const endedStreamProbeTimeout = 10 * time.Second

func wsSubscriberID(client *wsClient, terminalID protocol.TerminalID) string {
	n := wsSubscriberCounter.Add(1)
	return fmt.Sprintf("%p:%s:%d", client, terminalID, n)
}

type attachReplayPayload struct {
	ghosttySnapshot       []byte
	ghosttySnapshotFormat string
	ghosttyCols           uint16
	ghosttyRows           uint16
	ghosttyBlocks         []pty.AttachBlockData
	ghosttyPlacements     []pty.KittyPlacement
	scrollbackTruncated   bool
	decision              string
}

func shouldIncludeAttachReplay(policy protocol.AttachPolicy) bool {
	return policy != protocol.AttachPolicyFreshSpawn
}

func buildAttachReplayPayload(info ptybackend.AttachInfo, policy protocol.AttachPolicy) attachReplayPayload {
	if !shouldIncludeAttachReplay(policy) {
		return attachReplayPayload{decision: "omit_replay_for_policy"}
	}
	if len(info.GhosttySnapshot) == 0 {
		return attachReplayPayload{decision: "no_snapshot"}
	}
	return attachReplayPayload{
		ghosttySnapshot:       info.GhosttySnapshot,
		ghosttySnapshotFormat: info.GhosttySnapshotFormat,
		ghosttyCols:           info.Cols,
		ghosttyRows:           info.Rows,
		ghosttyBlocks:         info.GhosttyBlocks,
		ghosttyPlacements:     info.GhosttyPlacements,
		scrollbackTruncated:   info.GhosttyScrollbackTruncated,
		decision:              "use_ghostty_snapshot",
	}
}

func (d *Daemon) detachSession(client *wsClient, terminalID protocol.TerminalID) {
	client.attachMu.Lock()
	stream, hasStream := client.attachedStreams[terminalID]
	if hasStream {
		delete(client.attachedStreams, terminalID)
	}
	client.attachMu.Unlock()
	if hasStream {
		_ = stream.Close()
	}
	if next, handedOn := d.ptySizes.release(client, terminalID); handedOn {
		d.applyPtySize(next.owner, terminalID)
	}
}

func (c *wsClient) streamsTo(terminal protocol.TerminalID) bool {
	c.attachMu.Lock()
	defer c.attachMu.Unlock()
	_, attached := c.attachedStreams[terminal]
	return attached
}

type terminalClient interface {
	commandOrder() *terminalOrder
}

func (c *wsClient) commandOrder() *terminalOrder { return &c.terminalOrder }

type terminalCommand struct {
	run  func()
	send func(answered func())
}

type terminalOrder struct {
	mu         sync.Mutex
	answers    sync.Cond
	queued     map[protocol.TerminalID][]*terminalCommand
	unanswered map[protocol.TerminalID]int
}

func (o *terminalOrder) queueBehindRunning(terminal protocol.TerminalID, command func()) bool {
	o.mu.Lock()
	defer o.mu.Unlock()
	queue, running := o.queued[terminal]
	if running {
		o.queued[terminal] = append(queue, &terminalCommand{run: command})
	}
	return running
}

func (o *terminalOrder) queue(terminal protocol.TerminalID, command func()) bool {
	return o.enqueue(terminal, &terminalCommand{run: command})
}

func (o *terminalOrder) enqueue(terminal protocol.TerminalID, command *terminalCommand) bool {
	o.mu.Lock()
	defer o.mu.Unlock()
	if o.queued == nil {
		o.queued = make(map[protocol.TerminalID][]*terminalCommand)
		o.unanswered = make(map[protocol.TerminalID]int)
		o.answers.L = &o.mu
	}
	queue, running := o.queued[terminal]
	o.queued[terminal] = append(queue, command)
	return !running
}

func (o *terminalOrder) runQueued(terminal protocol.TerminalID) {
	for {
		o.mu.Lock()
		queue := o.queued[terminal]
		if len(queue) == 0 {
			delete(o.queued, terminal)
			o.mu.Unlock()
			return
		}
		next := queue[0]
		queue[0] = nil
		o.queued[terminal] = queue[1:]
		if next.send != nil {
			o.unanswered[terminal]++
			o.mu.Unlock()
			next.send(func() {
				o.mu.Lock()
				defer o.mu.Unlock()
				o.unanswered[terminal]--
				if o.unanswered[terminal] == 0 {
					delete(o.unanswered, terminal)
					o.answers.Broadcast()
				}
			})
		} else {
			for o.unanswered[terminal] > 0 {
				o.answers.Wait()
			}
			o.mu.Unlock()
			next.run()
		}
	}
}

func (d *Daemon) sendInTerminalOrder(client terminalClient, terminal protocol.TerminalID, send func(answered func())) {
	if d.sessionHost(d.terminals().owner(terminal)) == "" {
		d.inTerminalOrder(client, terminal, func() { send(func() {}) })
		return
	}
	if client.commandOrder().enqueue(terminal, &terminalCommand{send: send}) {
		d.runTerminalOrder(client, terminal)
	}
}

func (d *Daemon) inTerminalOrder(client terminalClient, terminal protocol.TerminalID, command func()) {
	if d.sessionHost(d.terminals().owner(terminal)) != "" {
		d.offPumpInTerminalOrder(client, terminal, command)
		return
	}
	if !client.commandOrder().queueBehindRunning(terminal, command) {
		command()
	}
}

func (d *Daemon) sessionOrder(session protocol.SessionID) protocol.TerminalID {
	if terminal := d.primaryTerminal(session); terminal != "" {
		return terminal
	}
	return protocol.TerminalID("session/" + string(session))
}

func (d *Daemon) offPumpInTerminalOrder(client terminalClient, terminal protocol.TerminalID, command func()) {
	if !client.commandOrder().queue(terminal, command) {
		return
	}
	d.runTerminalOrder(client, terminal)
}

func (d *Daemon) runTerminalOrder(client terminalClient, terminal protocol.TerminalID) {
	if !d.life.Go("terminalOrder", func() { client.commandOrder().runQueued(terminal) }) {
		client.commandOrder().runQueued(terminal)
	}
}

func (d *Daemon) detachAllSessions(client *wsClient) {
	client.attachMu.Lock()
	streams := make([]ptybackend.Stream, 0, len(client.attachedStreams))
	for _, stream := range client.attachedStreams {
		streams = append(streams, stream)
	}
	client.attachedStreams = make(map[protocol.TerminalID]ptybackend.Stream)
	client.attachMu.Unlock()
	for _, stream := range streams {
		_ = stream.Close()
	}
}

func (d *Daemon) detachProfileSessions(client *wsClient) {
	if client.machineLink || d.enrollmentStatus().IsOutpost() {
		return
	}
	client.attachMu.Lock()
	var detachedIDs []protocol.TerminalID
	var streams []ptybackend.Stream
	for terminalID, stream := range client.attachedStreams {
		if d.isMoveCheckTerminal(harness.TerminalID(terminalID)) {
			continue
		}
		detachedIDs = append(detachedIDs, terminalID)
		streams = append(streams, stream)
		delete(client.attachedStreams, terminalID)
	}
	client.attachMu.Unlock()
	for _, stream := range streams {
		_ = stream.Close()
	}
	for _, terminalID := range detachedIDs {
		if next, handedOn := d.ptySizes.release(client, terminalID); handedOn {
			d.applyPtySize(next.owner, terminalID)
		}
	}
}

func (d *Daemon) clientTerminalContext(call appCall, terminal protocol.TerminalID) context.Context {
	if call.client.machineLink || d.enrollmentStatus().IsOutpost() || d.isMoveCheckTerminal(harness.TerminalID(terminal)) {
		return d.daemonContext()
	}
	return call.profileEnded
}

func (d *Daemon) releasePtySizes(client terminalClient) {
	for _, next := range d.ptySizes.releaseAll(client) {
		d.applyPtySize(next.owner, next.terminal)
	}
	pausepoint.At(pausepoint.PtySizesReleased)
}

func harnessID(raw string) string {
	return strings.TrimSpace(strings.ToLower(raw))
}

func namesHome(cwd string) bool {
	trimmed := strings.TrimSpace(cwd)
	return trimmed == "~" || strings.HasPrefix(trimmed, "~/")
}

func expandHome(cwd, home string) string {
	if home == "" || !namesHome(cwd) {
		return cwd
	}
	return filepath.Join(home, strings.TrimPrefix(strings.TrimSpace(cwd), "~"))
}

func (d *Daemon) sendSpawnFailure(client *wsClient, sessionID protocol.SessionID, err error) {
	errMsg := ""
	if err != nil {
		errMsg = err.Error()
	}
	if strings.TrimSpace(errMsg) == "" {
		errMsg = "spawn failed"
	}
	d.sendToClient(client, protocol.SpawnResultMessage{
		Event:   protocol.EventSpawnResult,
		ID:      sessionID,
		Success: false,
		Error:   protocol.Ptr(errMsg),
	})
}

func buildSpawnSessionRecord(msg *protocol.SpawnSessionMessage, agent, cwd, label, profileID string, existing *protocol.Session, startsLaunching, isShell, pluginReportsNoState bool, parentSessionID protocol.SessionID, branchInfo *git.BranchInfo, now time.Time) *protocol.Session {
	nowStr := string(protocol.NewTimestamp(now))
	state := protocol.SessionStateLaunching
	if isShell {
		state = protocol.SessionStateIdle
	}
	stateSince, stateUpdatedAt := nowStr, nowStr
	if existing != nil && !startsLaunching && existing.State != protocol.SessionStateRecoverable {
		state, stateSince, stateUpdatedAt = existing.State, existing.StateSince, existing.StateUpdatedAt
		if stateSince == "" {
			stateSince = nowStr
		}
		if stateUpdatedAt == "" {
			stateUpdatedAt = nowStr
		}
	}
	if pluginReportsNoState {
		state, stateSince, stateUpdatedAt = protocol.SessionStateWorking, nowStr, nowStr
	}
	session := &protocol.Session{ID: msg.ID, Label: label, Agent: protocol.SessionAgent(agent), Directory: cwd, State: state, StateSince: stateSince, StateUpdatedAt: stateUpdatedAt, LastSeen: nowStr, ProfileID: profileID}
	if protocol.Deref(msg.Priority) {
		session.Priority = protocol.Ptr(true)
	}
	if existing != nil {
		session.Priority = existing.Priority
	}
	if parentSessionID != "" {
		session.ParentSessionID = protocol.Ptr(parentSessionID)
	}
	applyBranchInfo(session, branchInfo)
	return session
}

func applyBranchInfo(session *protocol.Session, branchInfo *git.BranchInfo) {
	if branchInfo == nil {
		return
	}
	if branchInfo.Branch != "" {
		session.Branch = protocol.Ptr(branchInfo.Branch)
	}
	if branchInfo.IsWorktree {
		session.IsWorktree = protocol.Ptr(true)
	}
	if branchInfo.MainRepo != "" {
		session.MainRepo = protocol.Ptr(branchInfo.MainRepo)
	}
	if branchInfo.Repository != "" {
		session.Repository = protocol.Ptr(branchInfo.Repository)
	}
	if branchInfo.Origin != "" {
		session.RepositoryOrigin = protocol.Ptr(branchInfo.Origin)
	}
}

func (d *Daemon) handleSpawnSession(call appCall, msg *protocol.SpawnSessionMessage) {
	client := call.client
	if strings.TrimSpace(msg.ProfileID) == "" {
		msg.ProfileID = call.profile
	}
	placed, rejection := d.runSpawnPipelineReporting(msg, internalSpawnPolicy{userStarted: true, requester: client, opener: client})
	d.answerSpawn(client, msg.ID, placed, rejection)
}

func (d *Daemon) answerSpawn(client *wsClient, sessionID protocol.SessionID, placed placementOutcome, rejection *spawnRejection) {
	if rejection != nil {
		d.sendSpawnRejection(client, sessionID, rejection)
		return
	}
	result := protocol.SpawnResultMessage{Event: protocol.EventSpawnResult, ID: placed.session, Success: true}
	if placed.shown != "" {
		result.Shown = protocol.Ptr(placed.shown)
	}
	if placed.paneID != "" {
		result.DesktopID = protocol.Ptr(placed.desktopID)
		result.PaneID = protocol.Ptr(placed.paneID)
	}
	d.sendToClient(client, result)
}

func (d *Daemon) sendSpawnRejection(client *wsClient, sessionID protocol.SessionID, rejection *spawnRejection) {
	if rejection.commandError != "" {
		d.sendCommandError(client, protocol.CmdSpawnSession, rejection.commandError)
		return
	}
	d.sendSpawnFailure(client, sessionID, rejection.err)
}

func buildStoredIntentSpawn(session *protocol.Session, intent store.LaunchIntent, start checkout.Admission, cols, rows int) (*protocol.SpawnSessionMessage, internalSpawnPolicy) {
	spawnMsg := &protocol.SpawnSessionMessage{
		Cmd:       protocol.CmdSpawnSession,
		ID:        session.ID,
		Host:      session.Host,
		Cwd:       session.Directory,
		Agent:     session.Agent,
		Kind:      protocol.Ptr(session.Kind),
		ProfileID: session.ProfileID,
		Cols:      cols,
		Rows:      rows,
		YoloMode:  protocol.Ptr(intent.YoloMode),
	}
	if intent.Executable != "" {
		spawnMsg.Executable = protocol.Ptr(intent.Executable)
	}
	if intent.Model != "" {
		spawnMsg.Model = protocol.Ptr(intent.Model)
	}
	if intent.Effort != "" {
		spawnMsg.Effort = protocol.Ptr(intent.Effort)
	}
	launch := intent.UnattendedLaunch
	if !launch.IsZero() {
		launch = launch.WithLegacyDefaults()
		spawnMsg.Model = protocol.Ptr(launch.Model)
		spawnMsg.Effort = protocol.Ptr(launch.Effort)
		spawnMsg.Executable = protocol.Ptr(launch.Executable)
	}
	return spawnMsg, internalSpawnPolicy{
		unattendedLaunch:      launch,
		approvalRoute:         intent.ApprovalRoute,
		preserveApprovalRoute: true,
		command:               intent.Command,
		start:                 &start,
	}
}

func (d *Daemon) runStoredIntentSpawn(msg *protocol.SpawnSessionMessage, policy internalSpawnPolicy) error {
	return d.resumeAsMember(msg.ID, func() error {
		if policy.command != nil {
			return d.retryOutpostCommand(msg, policy)
		}
		if rejection := d.runSpawnPipeline(msg, policy); rejection != nil {
			return rejection.reason()
		}
		return nil
	})
}

func (d *Daemon) reviveSessionForAttach(msg *protocol.AttachSessionMessage) error {
	if msg.Cols == nil || msg.Rows == nil || *msg.Cols <= 0 || *msg.Rows <= 0 {
		return errors.New("revive requires pty geometry")
	}
	pausepoint.At(pausepoint.AttachRevivePending)
	sessionID, _ := d.shownIn(msg.ID)
	return d.reviveSession(sessionID, int(*msg.Cols), int(*msg.Rows))
}

func (d *Daemon) reviveSession(sessionID protocol.SessionID, cols, rows int) error {
	if session := d.store.Get(sessionID); session != nil && protocol.Deref(session.Host) == "" {
		d.awaitHarness(session.Agent)
	}
	var complete launchCompletion
	var retryCommand *storedIntentResume
	err := d.resumeAsMember(sessionID, func() error {
		return d.worktreeMaintenance.ProtectFromAutomaticCleanup(d.life.Context(), func(protection foregroundCleanupProtection) error {
			lock := d.lockSessionLifecycle(sessionID)
			defer lock.unlock()
			phase := d.sessionPhase(context.Background(), sessionID)
			switch phase {
			case sessionPhaseClosing:
				return errors.New("session is closing")
			case sessionPhaseLaunching:
				return errors.New("session is launching")
			case sessionPhaseClosed:
				return errors.New("session not recoverable")
			}
			session := d.store.Get(sessionID)
			if session == nil {
				return errors.New("session not recoverable")
			}
			if phase == sessionPhaseLive || (phase == sessionPhaseHidden && d.chat(session)) {
				return nil
			}
			if !d.serverOwns(sessionID) && session.State != protocol.SessionStateRecoverable {
				return errors.New("session not recoverable")
			}
			intent, ok := d.store.LaunchIntent(sessionID)
			if !ok {
				return errors.New("no stored launch intent")
			}
			start, err := d.admitRecordedStart(protection.Context(), session, session.Directory)
			if err != nil {
				return err
			}
			spawnMsg, policy := buildStoredIntentSpawn(session, intent, start, cols, rows)
			if owed := d.sessionMonitor(sessionID).OwedInitialPrompt(); owed != "" {
				spawnMsg.InitialPrompt = protocol.Ptr(owed)
			}
			if policy.command != nil {
				retryCommand = &storedIntentResume{msg: spawnMsg, policy: policy}
				return nil
			}
			placed, rejection := d.runSpawnPipelineLocked(protection, spawnMsg, policy)
			complete = placed.launch
			return rejection.reason()
		})
	})
	complete.finish()
	if err != nil {
		return err
	}
	if retryCommand != nil {
		return d.runStoredIntentSpawn(retryCommand.msg, retryCommand.policy)
	}
	return nil
}

func (d *Daemon) reviveRecoverableAgents(homeCtx context.Context, host string) {
	if homeCtx == nil || homeCtx.Err() != nil {
		return
	}
	pausepoint.At(pausepoint.RecoverableAgentsReviving)
	for _, session := range d.store.List("") {
		if homeCtx.Err() != nil || d.stopping() {
			return
		}
		if phase := d.sessionLifecyclePhase(session.ID); phase == sessionPhaseLaunching || phase == sessionPhaseClosing {
			continue
		}
		if session.State != protocol.SessionStateRecoverable {
			if !d.serverOwns(session.ID) || d.hidden(session.ID) || d.store.GetSessionExit(session.ID) != nil || d.sessionHasLiveWorker(session.ID) {
				continue
			}
		}
		if protocol.Deref(session.Host) != host || d.copiedSession(session.ID) || session.Agent == protocol.AgentShellValue || !d.knowsHarness(string(session.Agent)) || d.chat(session) {
			continue
		}
		if err := d.reviveSession(session.ID, 80, 24); err != nil {
			d.logf("recovery: reviving session %s failed: %v", session.ID, err)
		}
	}
}

func (d *Daemon) handleAttachSession(call appCall, msg *protocol.AttachSessionMessage) {
	client, attachCtx := call.client, d.clientTerminalContext(call, msg.ID)
	if attachCtx.Err() != nil {
		return
	}
	subID := wsSubscriberID(client, msg.ID)
	policy := protocol.Deref(msg.AttachPolicy)
	attachOptions := ptybackend.AttachOptions{OmitReplay: !shouldIncludeAttachReplay(policy)}

	terminal := msg.ID
	info, stream, err := d.router().Attach(attachCtx, terminal, subID, attachOptions)
	revived := false
	if err != nil && attachCtx.Err() == nil && errors.Is(err, pty.ErrSessionNotFound) && protocol.Deref(msg.AttachPolicy) == protocol.AttachPolicyRevive {
		attachErr := err
		if reviveErr := d.reviveSessionForAttach(msg); reviveErr != nil {
			err = errors.Join(attachErr, reviveErr)
		} else if attachCtx.Err() == nil {
			info, stream, err = d.router().Attach(attachCtx, terminal, subID, attachOptions)
			if err == nil {
				revived = true
			}
		}
	}
	if attachCtx.Err() != nil {
		if stream != nil {
			_ = stream.Close()
		}
		return
	}
	if errors.Is(err, pty.ErrSessionNotFound) && policy != protocol.AttachPolicyRevive {
		if sessionID, shown := d.shownIn(terminal); shown {
			if exit := d.clientStore(client).GetSessionExitScreen(sessionID); exit != nil {
				d.sendToClient(client, protocol.AttachResultMessage{
					Event:   protocol.EventAttachResult,
					ID:      terminal,
					Success: true,
					Running: protocol.Ptr(false),
					Exit:    exit.TerminalExit(),
					Screen:  &protocol.AgentPeekScreen{Text: exit.Text, Cols: exit.Cols, Rows: exit.Rows},
				})
				return
			}
		}
	}

	if err != nil {
		d.sendToClient(client, protocol.AttachResultMessage{
			Event:   protocol.EventAttachResult,
			ID:      msg.ID,
			Success: false,
			Error:   protocol.Ptr(err.Error()),
		})
		return
	}
	replay := buildAttachReplayPayload(info, policy)
	d.logf(
		"PTY attach result: id=%s policy=%s running=%v last_seq=%d ghostty_snapshot_bytes=%d snapshot_format=%s scrollback_truncated=%v replay_decision=%s size=%dx%d",
		msg.ID,
		policy,
		info.Running,
		info.LastSeq,
		len(replay.ghosttySnapshot),
		replay.ghosttySnapshotFormat,
		replay.scrollbackTruncated,
		replay.decision,
		info.Cols,
		info.Rows,
	)

	client.attachMu.Lock()
	if attachCtx.Err() != nil {
		client.attachMu.Unlock()
		_ = stream.Close()
		return
	}
	previous := client.attachedStreams[msg.ID]
	client.attachedStreams[msg.ID] = stream
	client.attachMu.Unlock()
	if previous != nil && previous != stream {
		_ = previous.Close()
	}
	result := protocol.AttachResultMessage{
		Event:   protocol.EventAttachResult,
		ID:      msg.ID,
		Success: true,
		LastSeq: protocol.Ptr(int(info.LastSeq)),
		Cols:    protocol.Ptr(int(info.Cols)),
		Rows:    protocol.Ptr(int(info.Rows)),
		Pid:     protocol.Ptr(info.PID),
		Running: protocol.Ptr(info.Running),
	}
	if revived {
		result.Revived = protocol.Ptr(true)
	}
	if len(replay.ghosttySnapshot) > 0 {
		result.Snapshot = &protocol.AttachSnapshot{
			Cols:                int(replay.ghosttyCols),
			Rows:                int(replay.ghosttyRows),
			SnapshotB64:         base64.StdEncoding.EncodeToString(replay.ghosttySnapshot),
			Format:              protocol.Ptr(replay.ghosttySnapshotFormat),
			Blocks:              attachBlocksToProtocol(replay.ghosttyBlocks),
			Placements:          placementsToProtocol(replay.ghosttyPlacements),
			ScrollbackTruncated: replay.scrollbackTruncated,
		}
	}
	d.sendToClient(client, result)
	if !d.life.Go("forwardPTYStreamEvents", func() { d.forwardPTYStreamEvents(client, msg.ID, stream, attachCtx) }) {
		d.detachSession(client, msg.ID)
	}
}

func attachBlocksToProtocol(blocks []pty.AttachBlockData) []protocol.AttachBlock {
	if len(blocks) == 0 {
		return nil
	}
	out := make([]protocol.AttachBlock, len(blocks))
	for i, b := range blocks {
		out[i] = protocol.AttachBlock{
			ID:             int(b.ID),
			Pending:        b.Pending,
			PromptRow:      int(b.PromptRow),
			InputRow:       int32PtrToInt(b.InputRow),
			InputCol:       int32PtrToInt(b.InputCol),
			OutputStartRow: int32PtrToInt(b.OutputStartRow),
			EndRow:         int32PtrToInt(b.EndRow),
			Command:        b.Command,
			ExitCode:       int32PtrToInt(b.ExitCode),
		}
	}
	return out
}

func int32PtrToInt(v *int32) *int {
	if v == nil {
		return nil
	}
	n := int(*v)
	return &n
}

func (d *Daemon) handleGetScreenSnapshot(client *wsClient, msg *protocol.GetScreenSnapshotMessage) {
	result, err := Call[protocol.GetScreenSnapshotResultMessage](context.Background(), d.router(), *msg)
	if err != nil {
		result = protocol.GetScreenSnapshotResultMessage{
			Event:   protocol.EventGetScreenSnapshotResult,
			ID:      msg.ID,
			Success: false,
			Error:   protocol.Ptr(err.Error()),
		}
	}
	d.sendToClient(client, result)
}

func (d *Daemon) handleDetachSessionWS(client *wsClient, msg *protocol.DetachSessionMessage) {
	d.detachSession(client, msg.ID)
}

func encodePtyOutputMessage(client *wsClient, terminalID protocol.TerminalID, event ptybackend.OutputEvent) (outboundMessage, error) {
	if client.HasCapability(protocol.CapabilityBinaryPtyOutput) {
		frame, err := protocol.EncodePtyOutputFrame(terminalID, event.Seq, event.Data)
		if err != nil {
			return outboundMessage{}, err
		}
		return outboundMessage{kind: messageKindBinary, payload: frame}, nil
	}
	encoded := base64.StdEncoding.EncodeToString(event.Data)
	wsEvent := &protocol.WebSocketEvent{
		Event: protocol.EventPtyOutput,
		ID:    protocol.Ptr(string(terminalID)),
		Data:  protocol.Ptr(encoded),
		Seq:   protocol.Ptr(int(event.Seq)),
	}
	payload, err := json.Marshal(wsEvent)
	if err != nil {
		return outboundMessage{}, err
	}
	return outboundMessage{kind: messageKindText, payload: payload}, nil
}

func (d *Daemon) forwardPTYStreamEvents(client *wsClient, terminalID protocol.TerminalID, stream ptybackend.Stream, profileCtx context.Context) {
	d.logf("pty stream forward start: id=%s", terminalID)
	defer func() {
		client.attachMu.Lock()
		current, ok := client.attachedStreams[terminalID]
		if ok && current == stream {
			delete(client.attachedStreams, terminalID)
		}
		client.attachMu.Unlock()
		d.logf("pty stream forward stop: id=%s", terminalID)
	}()

	events := stream.Events()
	for {
		var (
			event ptybackend.OutputEvent
			ok    bool
		)
		select {
		case <-profileCtx.Done():
			_ = stream.Close()
			return
		case event, ok = <-events:
			if !ok {
				goto ended
			}
		}
		if profileCtx.Err() != nil {
			_ = stream.Close()
			return
		}
		acknowledge := func() {
			if acknowledged, ok := stream.(interface{ Acknowledge() }); ok {
				acknowledged.Acknowledge()
			}
		}
		switch event.Kind {
		case ptybackend.OutputEventKindOutput:
			if d.debugLogging {
				d.logf(
					"pty_output forward: id=%s seq=%d bytes=%d preview=%q",
					terminalID,
					event.Seq,
					len(event.Data),
					previewBinaryForLog(event.Data),
				)
			}
			outbound, err := encodePtyOutputMessage(client, terminalID, event)
			if err != nil {
				d.logf("pty_output marshal failed: id=%s seq=%d err=%v", terminalID, event.Seq, err)
				acknowledge()
				continue
			}
			if !d.sendStream(client, outbound) {
				d.logf("pty_output send failed, closing stream: id=%s seq=%d", terminalID, event.Seq)
				d.desyncPTYStream(client, terminalID, stream)
				return
			}
		case ptybackend.OutputEventKindPlacements:
			if !client.HasCapability(protocol.CapabilityKittyImages) {
				acknowledge()
				continue
			}
			outbound, err := encodeKittyPlacementsMessage(terminalID, event)
			if err != nil {
				d.logf("kitty_placements marshal failed: id=%s seq=%d err=%v", terminalID, event.Seq, err)
				acknowledge()
				continue
			}
			if !d.sendStream(client, outbound) {
				d.logf("kitty_placements send failed, closing stream: id=%s seq=%d", terminalID, event.Seq)
				d.desyncPTYStream(client, terminalID, stream)
				return
			}
		case ptybackend.OutputEventKindResize:
			wsEvent := &protocol.WebSocketEvent{
				Event: protocol.EventPtyResized,
				ID:    protocol.Ptr(string(terminalID)),
				Cols:  protocol.Ptr(int(event.Cols)),
				Rows:  protocol.Ptr(int(event.Rows)),
			}
			if event.XPixel > 0 && event.YPixel > 0 {
				wsEvent.Xpixel = protocol.Ptr(int(event.XPixel))
				wsEvent.Ypixel = protocol.Ptr(int(event.YPixel))
			}
			payload, err := json.Marshal(wsEvent)
			if err != nil {
				acknowledge()
				continue
			}
			if !d.sendStream(client, outboundMessage{kind: messageKindText, payload: payload}) {
				d.desyncPTYStream(client, terminalID, stream)
				return
			}
		case ptybackend.OutputEventKindDesync:
			if d.debugLogging {
				d.logf("pty_desync forward: id=%s reason=%s", terminalID, event.Reason)
			}
			wsEvent := &protocol.WebSocketEvent{
				Event:  protocol.EventPtyDesync,
				ID:     protocol.Ptr(string(terminalID)),
				Reason: protocol.Ptr(event.Reason),
			}
			payload, err := json.Marshal(wsEvent)
			if err != nil {
				acknowledge()
				continue
			}
			if !d.sendOutbound(client, outboundMessage{kind: messageKindText, payload: payload}) {
				_ = stream.Close()
				return
			}
			if event.Kind == ptybackend.OutputEventKindDesync {
				acknowledge()
				_ = stream.Close()
				return
			}
		}
		acknowledge()
	}

ended:
	if profileCtx.Err() != nil {
		return
	}
	d.logf("pty stream events closed: id=%s", terminalID)
	d.resyncEndedStream(client, terminalID, stream)
}

func (d *Daemon) resyncEndedStream(client *wsClient, terminalID protocol.TerminalID, stream ptybackend.Stream) {
	client.attachMu.Lock()
	current, attached := client.attachedStreams[terminalID]
	client.attachMu.Unlock()
	if !attached || current != stream {
		return
	}
	terminal := harness.TerminalID(terminalID)
	if !d.terminalNeedsResync(d.life.Context(), terminal) {
		return
	}
	d.logf("pty stream ended while its terminal runs: id=%s; asking the app to reattach", terminalID)
	d.sendPTYDesync(client, terminalID, "runtime_stream_ended")
}

func (d *Daemon) desyncPTYStream(client *wsClient, terminalID protocol.TerminalID, stream ptybackend.Stream) {
	_ = stream.Close()
	d.sendPTYDesync(client, terminalID, "stream_backpressure")
}

func (d *Daemon) sendPTYDesync(client *wsClient, terminalID protocol.TerminalID, reason string) {
	payload, err := json.Marshal(&protocol.WebSocketEvent{
		Event:  protocol.EventPtyDesync,
		ID:     protocol.Ptr(string(terminalID)),
		Reason: protocol.Ptr(reason),
	})
	if err == nil {
		d.sendOutbound(client, outboundMessage{kind: messageKindText, payload: payload})
	}
}

func (d *Daemon) handlePtyInput(client *wsClient, msg *protocol.PtyInputMessage) {
	if sessionmonitor.IsUserKeystrokeSource(strings.TrimSpace(protocol.Deref(msg.Source))) {
		d.claimPtySize(client, msg.ID)
	}
	written := d.clock.Hold()
	d.sendInTerminalOrder(client, msg.ID, func(answered func()) {
		receivedAt := time.Now()
		source := strings.TrimSpace(protocol.Deref(msg.Source))
		if d.debugLogging {
			d.logf("pty_input: id=%s bytes=%d source=%s", msg.ID, len(msg.Data), source)
		}
		write := protocol.TerminalWriteMessage{Cmd: protocol.CmdTerminalWrite, TerminalID: msg.ID, Data: msg.Data, Source: source}
		d.router().Send(write, func(err error) {
			answered()
			pausepoint.Done(pausepoint.RemoteInputAnswered, err)
			d.ptyInputAnswered(client, msg, receivedAt, err)
			written()
		})
	})
}

func (d *Daemon) ptyInputAnswered(client *wsClient, msg *protocol.PtyInputMessage, receivedAt time.Time, writeErr error) {
	elapsed := time.Since(receivedAt)
	d.recordSupportInputTrace(msg, receivedAt, elapsed, writeErr)
	if writeErr != nil {
		remote := d.sessionHost(d.terminals().owner(msg.ID)) != ""
		if !errors.Is(writeErr, bridge.ErrUnanswered) && (remote || !errors.Is(writeErr, pty.ErrSessionNotFound)) && sessionmonitor.IsUserKeystrokeSource(strings.TrimSpace(protocol.Deref(msg.Source))) {
			d.sendTerminalRefusal(client, protocol.CmdPtyInput, msg.ID, writeErr)
		}
		if shouldLogPtyCommandError(writeErr) {
			d.logf("pty_input failed for %s: %v", msg.ID, writeErr)
		}
	} else if d.debugLogging {
		d.logf("pty_input ok: id=%s bytes=%d", msg.ID, len(msg.Data))
	}
	if probeID := strings.TrimSpace(protocol.Deref(msg.ProbeID)); probeID != "" && client != nil {
		result := &protocol.PtyInputProbeResultMessage{Event: protocol.EventPtyInputProbeResult, ID: msg.ID, ProbeID: probeID, Success: writeErr == nil, WriteDurationUs: int(elapsed.Microseconds())}
		if writeErr != nil {
			result.Error = protocol.Ptr(writeErr.Error())
		}
		d.sendToClient(client, result)
	}
}

func (d *Daemon) handleTerminalPointerActivity(client *wsClient, msg *protocol.TerminalPointerActivityMessage) {
	d.claimPtySize(client, msg.ID)
	d.sendInTerminalOrder(client, msg.ID, func(answered func()) {
		d.router().Send(*msg, func(error) { answered() })
	})
}

func (d *Daemon) handleTerminalFocus(client *wsClient, msg *protocol.TerminalFocusMessage) {
	d.claimPtySize(client, msg.ID)
	d.noteTerminalFocus(msg.ID)
}

func (d *Daemon) claimPtySize(client terminalClient, terminal protocol.TerminalID) {
	if d.ptySizes.claim(client, terminal) {
		d.applyPtySize(client, terminal)
	}
}

type ptyGeometry struct {
	Cols   int `json:"cols"`
	Rows   int `json:"rows"`
	XPixel int `json:"xpixel,omitempty"`
	YPixel int `json:"ypixel,omitempty"`
}

func (d *Daemon) projectSessionPTYResized(ev bus.Event) {
	geometry, ok := decodeFact[ptyGeometry](d, ev)
	if !ok {
		return
	}
	event := &protocol.WebSocketEvent{
		Event: protocol.EventPtyResized,
		ID:    protocol.Ptr(ev.Subject),
		Cols:  protocol.Ptr(geometry.Cols),
		Rows:  protocol.Ptr(geometry.Rows),
	}
	if geometry.XPixel > 0 && geometry.YPixel > 0 {
		event.Xpixel = protocol.Ptr(geometry.XPixel)
		event.Ypixel = protocol.Ptr(geometry.YPixel)
	}
	sessionID := d.terminalSessionOwner(protocol.TerminalID(ev.Subject))
	d.projectSessionMessage(d.sessionProfileOwner(sessionID), sessionID, event)
}

func (d *Daemon) handlePtyResize(client *wsClient, msg *protocol.PtyResizeMessage) {
	if msg.Cols <= 0 || msg.Rows <= 0 || msg.Cols > maxPTYDimValue || msg.Rows > maxPTYDimValue {
		d.sendCommandError(client, protocol.CmdPtyResize, fmt.Sprintf("invalid terminal size cols=%d rows=%d (expected 1..%d)", msg.Cols, msg.Rows, maxPTYDimValue))
		return
	}
	if d.ptySizes.request(client, *msg) {
		d.applyPtySize(client, msg.ID)
	}
}

func (d *Daemon) applyPtySize(owner terminalClient, terminal protocol.TerminalID) {
	d.sendInTerminalOrder(owner, terminal, func(answered func()) {
		stillOwner := d.ptySizes.applyIfOwner(owner, terminal, func(size protocol.PtyResizeMessage) {
			d.router().Send(size, func(err error) {
				answered()
				if err != nil && shouldLogPtyCommandError(err) {
					d.logf("pty_resize failed for %s: %v", size.ID, err)
					if !errors.Is(err, bridge.ErrUnanswered) && d.sessionHost(d.terminals().owner(size.ID)) != "" {
						d.sendTerminalRefusal(owner, protocol.CmdPtyResize, size.ID, err)
					}
				}
			})
		})
		if !stillOwner {
			answered()
		}
	})
}

var hexColorPattern = sync.OnceValue(func() *regexp.Regexp {
	return regexp.MustCompile(`^#[0-9a-fA-F]{6}$`)
})

func sanitizeThemeColor(value string) string {
	if hexColorPattern().MatchString(value) {
		return value
	}
	return ""
}

func sanitizeANSIPalette(values []string) (palette [16]string, ok bool) {
	if len(values) != len(palette) {
		return palette, false
	}
	for i, value := range values {
		if !hexColorPattern().MatchString(value) {
			return [16]string{}, false
		}
		palette[i] = value
	}
	return palette, true
}

func (d *Daemon) registerTerminalCommands(commands *commandRegistry) {
	onAppCall(commands, protocol.CmdAttachSession, func(_ *wsClient, msg *protocol.AttachSessionMessage) way {
		if protocol.Deref(msg.AttachPolicy) == protocol.AttachPolicyRevive {
			return besideClientInOrder(msg.ID)
		}
		return inOrder(msg.ID)
	}, refusedInRecovery, d.handleAttachSession)
	onApp(commands, protocol.CmdDetachSession, func(_ *wsClient, msg *protocol.DetachSessionMessage) way {
		return inOrder(msg.ID)
	}, refusedInRecovery, d.handleDetachSessionWS)
	onApp(commands, protocol.CmdGetScreenSnapshot, func(_ *wsClient, msg *protocol.GetScreenSnapshotMessage) way {
		return inOrder(msg.ID)
	}, servedInRecovery, d.handleGetScreenSnapshot)
	onApp(commands, protocol.CmdGetKittyImage, func(_ *wsClient, msg *protocol.GetKittyImageMessage) way {
		return inOrder(msg.ID)
	}, servedInRecovery, d.handleGetKittyImage)
	onApp(commands, protocol.CmdPtyInput, sendsAheadOfAnswers, refusedInRecovery, d.handlePtyInput).quiet()
	onApp(commands, protocol.CmdTerminalPointerActivity, sendsAheadOfAnswers, servedInRecovery, d.handleTerminalPointerActivity).quiet()
	onApp(commands, protocol.CmdTerminalFocus, sendsAheadOfAnswers, servedInRecovery, d.handleTerminalFocus).quiet()
	onApp(commands, protocol.CmdPtyResize, sendsAheadOfAnswers, refusedInRecovery, d.handlePtyResize)
	onApp(commands, protocol.CmdSetTerminalTheme, holdsClientThenQueues, servedInRecovery, d.handleSetTerminalTheme)
	onApp(commands, protocol.CmdSupportSnapshot, holdsClient, servedInRecovery, d.handleSupportSnapshot).quiet()
}

func (d *Daemon) handleSetTerminalTheme(client *wsClient, msg *protocol.SetTerminalThemeMessage) {
	ansiPalette, paletteOK := sanitizeANSIPalette(msg.AnsiPalette)
	theme := pty.TerminalTheme{
		Foreground:  sanitizeThemeColor(msg.Foreground),
		Background:  sanitizeThemeColor(msg.Background),
		Cursor:      sanitizeThemeColor(msg.Cursor),
		ANSIPalette: ansiPalette,
	}
	if theme.Foreground != msg.Foreground || theme.Background != msg.Background || theme.Cursor != msg.Cursor || !paletteOK {
		d.logf("set_terminal_theme: invalid color field(s) blanked, got fg=%q bg=%q cursor=%q palette_len=%d", msg.Foreground, msg.Background, msg.Cursor, len(msg.AnsiPalette))
	}
	_, _ = Call[struct{}](context.Background(), d.router(), protocol.TerminalThemeMessage{
		Cmd: protocol.CmdTerminalTheme, Foreground: theme.Foreground, Background: theme.Background, Cursor: theme.Cursor, AnsiPalette: theme.ANSIPalette[:],
	})
	for _, outpost := range d.outpostsUpdatedMessage().Outposts {
		if outpost.Reach == protocol.OutpostReachReachable {
			d.life.Go("outpostTheme", func() {
				if err := d.sendOutpostTheme(d.life.Context(), outpost.ID); err != nil {
					d.logf("outpost theme: %v", err)
				}
			})
		}
	}
}

func parseSignal(name string) syscall.Signal {
	switch strings.ToUpper(strings.TrimSpace(name)) {
	case "", "SIGTERM", "TERM":
		return syscall.SIGTERM
	case "SIGINT", "INT":
		return syscall.SIGINT
	case "SIGHUP", "HUP":
		return syscall.SIGHUP
	case "SIGKILL", "KILL":
		return syscall.SIGKILL
	default:
		return syscall.SIGTERM
	}
}

func (d *Daemon) handleKillSession(client *wsClient, msg *protocol.KillSessionMessage) {
	sessionID := msg.ID
	if err := d.requireSessionHost(sessionID); err != nil {
		d.sendCommandError(client, protocol.CmdKillSession, err.Error())
		return
	}
	terminals := d.terminalsOf(sessionID)
	for _, terminal := range terminals {
		d.detachSession(client, terminal)
	}
	sig := parseSignal(protocol.Deref(msg.Signal))
	if d.sessionHost(sessionID) != "" {
		d.killSessionRuntimeAsync(sessionID, terminals, sig)
	} else {
		d.life.Go("killSessionRuntimeAsync", func() { d.killSessionRuntimeAsync(sessionID, terminals, sig) })
	}
}

func (d *Daemon) killSessionRuntimeAsync(sessionID protocol.SessionID, terminals []harness.TerminalID, sig syscall.Signal) {
	var err error
	for _, terminal := range terminals {
		if _, killErr := Call[struct{}](context.Background(), d.router(), protocol.TerminalKillMessage{Cmd: protocol.CmdTerminalKill, TerminalID: terminal, Signal: signalName(sig), Stop: protocol.Ptr(true)}); killErr != nil {
			if err == nil || errors.Is(err, pty.ErrSessionNotFound) {
				err = killErr
			}
		}
	}
	if err != nil {
		if shouldLogPtyCommandError(err) {
			d.logf("kill_session failed for %s: %v", sessionID, err)
		}
	}
}

func shouldLogPtyCommandError(err error) bool {
	return !errors.Is(err, pty.ErrSessionNotFound)
}

func signalName(sig syscall.Signal) string {
	switch sig {
	case syscall.SIGINT:
		return "SIGINT"
	case syscall.SIGHUP:
		return "SIGHUP"
	case syscall.SIGKILL:
		return "SIGKILL"
	default:
		return "SIGTERM"
	}
}
