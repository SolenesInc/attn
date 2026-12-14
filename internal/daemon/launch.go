package daemon

import (
	"context"
	"encoding/json"
	"fmt"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/crashpoint"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/launchcontract"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

// spawnLaunch is one run of a session's start. A launch placed first is recorded on its session
// from placement until the terminal starts; any other launch lives only for its run.
type spawnLaunch struct {
	recorded bool
	steps    []launchStep
}

type launchStep struct {
	protocol.LaunchStep
	run func(ctx context.Context) error
}

func (l *spawnLaunch) wire() []protocol.LaunchStep {
	out := make([]protocol.LaunchStep, len(l.steps))
	for i, step := range l.steps {
		out[i] = step.LaunchStep
	}
	return out
}

// adopt carries a stored launch's progress into the steps built for its next run: done steps
// stay done, and a step that was running when its run ended runs again.
func (l *spawnLaunch) adopt(stored []protocol.LaunchStep) {
	for i := range l.steps {
		for _, step := range stored {
			if step.State != protocol.LaunchStepStateDone || step.Kind != l.steps[i].Kind {
				continue
			}
			if step.Kind == protocol.LaunchStepKindRepository || step.Label == l.steps[i].Label {
				l.steps[i].LaunchStep = step
				break
			}
		}
	}
}

func (l *spawnLaunch) stepDone(kind protocol.LaunchStepKind) bool {
	for _, step := range l.steps {
		if step.Kind == kind && step.State == protocol.LaunchStepStateDone {
			return true
		}
	}
	return false
}

func failedStep(steps []protocol.LaunchStep) (int, bool) {
	for i, step := range steps {
		if step.State == protocol.LaunchStepStateFailed {
			return i, true
		}
	}
	return 0, false
}

// launchRequest is what a recorded launch needs to run again after a restart or a retry.
type launchRequest struct {
	Spawn       protocol.SpawnSessionMessage `json:"spawn"`
	Policy      launchPolicy                 `json:"policy"`
	Worktree    *launchWorktree              `json:"worktree,omitempty"`
	ResolvedCwd string                       `json:"resolved_cwd,omitempty"`
}

func (d *Daemon) marshalLaunchRequest(req *spawnRequest, policy launchPolicy) ([]byte, error) {
	return json.Marshal(launchRequest{Spawn: *req.msg, Policy: policy, Worktree: req.worktree, ResolvedCwd: req.resolvedCwd})
}

type launchPolicy struct {
	Command                *store.TerminalCommand              `json:"command,omitempty"`
	InstallWorkflowSkill   bool                                `json:"install_workflow_skill,omitempty"`
	RequireWorkflowSkill   bool                                `json:"require_workflow_skill,omitempty"`
	RecordsRepositoryTrust bool                                `json:"records_repository_trust,omitempty"`
	ParentSessionID        protocol.SessionID                  `json:"parent_session_id,omitempty"`
	UnattendedLaunch       launchcontract.UnattendedLaunchSpec `json:"unattended_launch,omitzero"`
	ApprovalRoute          launchcontract.ApprovalRoute        `json:"approval_route,omitempty"`
	PreserveApprovalRoute  bool                                `json:"preserve_approval_route,omitempty"`
	UserStarted            bool                                `json:"user_started,omitempty"`
	StartsLaunching        bool                                `json:"starts_launching,omitempty"`
}

// wireLaunch is a stored launch as clients see it: its steps, the folder and worktree its spawn
// asked for, which Change… on a failed launch starts from again, and the worktree it made here.
func wireLaunch(stored store.SessionLaunch) *protocol.SessionLaunch {
	launch := &protocol.SessionLaunch{Steps: stored.Steps}
	var request launchRequest
	if json.Unmarshal(stored.Request, &request) == nil {
		launch.Cwd = protocol.Ptr(request.Spawn.Cwd)
		launch.Worktree = request.Spawn.Worktree
		launch.Repository = request.Spawn.Repository
		if made := request.Worktree; made != nil && made.Path != "" && !made.Shared && protocol.Deref(request.Spawn.Host) == "" {
			launch.MadeWorktree = protocol.Ptr(made.Path)
		}
	}
	return launch
}

func launchPolicyOf(p internalSpawnPolicy) launchPolicy {
	return launchPolicy{
		Command: p.command, InstallWorkflowSkill: p.installWorkflowSkill, RequireWorkflowSkill: p.requireWorkflowSkill,
		RecordsRepositoryTrust: p.recordsRepositoryTrust, ParentSessionID: p.parentSessionID, UnattendedLaunch: p.unattendedLaunch,
		ApprovalRoute: p.approvalRoute, PreserveApprovalRoute: p.preserveApprovalRoute, UserStarted: p.userStarted, StartsLaunching: p.startsLaunching,
	}
}

func (r launchRequest) resumed() (*protocol.SpawnSessionMessage, internalSpawnPolicy) {
	msg := r.Spawn
	msg.Placement = nil
	p := r.Policy
	return &msg, internalSpawnPolicy{
		command: p.Command, installWorkflowSkill: p.InstallWorkflowSkill, requireWorkflowSkill: p.RequireWorkflowSkill,
		recordsRepositoryTrust: p.RecordsRepositoryTrust, parentSessionID: p.ParentSessionID, unattendedLaunch: p.UnattendedLaunch,
		approvalRoute: p.ApprovalRoute, preserveApprovalRoute: p.PreserveApprovalRoute, userStarted: p.UserStarted, startsLaunching: p.StartsLaunching,
		resumesLaunch: true,
	}
}

func (d *Daemon) storedLaunchRequest(id protocol.SessionID) (store.SessionLaunch, launchRequest, error) {
	stored, ok := d.store.SessionLaunch(id)
	if !ok {
		return store.SessionLaunch{}, launchRequest{}, fmt.Errorf("session %s has no launch", id)
	}
	var request launchRequest
	if err := json.Unmarshal(stored.Request, &request); err != nil {
		return stored, launchRequest{}, fmt.Errorf("decode the launch of session %s: %w", id, err)
	}
	return stored, request, nil
}

func (d *Daemon) placesFirst(req *spawnRequest) bool {
	return req.existingSession == nil && !req.addsTerminal && !req.placement.holder().holds()
}

func (d *Daemon) launchSteps(req *spawnRequest) []launchStep {
	host := protocol.Deref(req.msg.Host)
	name := d.launchHarnessName(req)
	var steps []launchStep
	if host != "" {
		steps = append(steps, launchStep{
			LaunchStep: protocol.LaunchStep{Kind: protocol.LaunchStepKindMachine, Label: "Reach " + d.outpostName(host)},
			run: func(ctx context.Context) error {
				if _, _, err := d.outpostConn(host); err != nil {
					return err
				}
				if !namesHome(req.cwd) {
					return nil
				}
				machine, err := Call[protocol.TerminalShellResult](ctx, d.router(), protocol.TerminalShellMessage{Cmd: protocol.CmdTerminalShell, Host: host})
				if err != nil {
					return err
				}
				return d.resolveLaunchCwd(req, expandHome(req.cwd, machine.Home))
			},
		})
	}
	if !req.isShell && (host != "" || !req.hasPluginDriver) {
		label := "Check " + name
		if host != "" {
			label += " on " + d.outpostName(host)
		}
		explicit := strings.TrimSpace(protocol.Deref(req.msg.Executable))
		steps = append(steps, launchStep{
			LaunchStep: protocol.LaunchStep{Kind: protocol.LaunchStepKindHarness, Label: label},
			run: func(ctx context.Context) error {
				return d.requireCatalogAgent(ctx, host, req.agent, explicit, req.startsSession)
			},
		})
	}
	if host != "" && !req.isShell {
		steps = append(steps, launchStep{
			LaunchStep: protocol.LaunchStep{Kind: protocol.LaunchStepKindNotebook, Label: "Sync the Notebook to " + d.outpostName(host)},
			run:        func(context.Context) error { return d.NotebookReady(host, req.profile.ID) },
		})
	}
	if req.repository != nil {
		steps = append(steps, d.repositoryLaunchStep(req))
	}
	steps = append(steps, d.launchWorktreeSteps(req)...)
	last := protocol.LaunchStep{Kind: protocol.LaunchStepKindTerminal, Label: "Start " + name}
	if req.chat() {
		last = protocol.LaunchStep{Kind: protocol.LaunchStepKindConversation, Label: "Start the " + name + " conversation"}
	}
	steps = append(steps, launchStep{LaunchStep: last})
	for i := range steps {
		steps[i].State = protocol.LaunchStepStatePending
	}
	return steps
}

func (d *Daemon) launchHarnessName(req *spawnRequest) string {
	if req.isShell {
		return "the shell"
	}
	if req.hasPluginDriver && req.pluginDriver.DisplayName != "" {
		return req.pluginDriver.DisplayName
	}
	if h, err := d.harness(req.agent); err == nil && h.Facts().DisplayName != "" {
		return h.Facts().DisplayName
	}
	return req.agent
}

func (d *Daemon) resolveLaunchCwd(req *spawnRequest, path string) error {
	req.cwd = path
	req.resolvedCwd = path
	if req.launch.recorded {
		if err := d.store.AddCheckedUnlessTeardown(d.spawnSessionRecord(req), req.chosenLabel()); err != nil {
			return fmt.Errorf("record the resolved folder of session %s: %w", req.msg.ID, err)
		}
	}
	return d.recordLaunchProgress(req)
}

// beginLaunch builds the launch's steps and, for a launch placed first, persists the session
// and its launch, places its pane and announces it before any step runs.
func (d *Daemon) beginLaunch(req *spawnRequest) *spawnRejection {
	id := req.msg.ID
	kind, err := d.launchKind(req)
	if err != nil {
		return &spawnRejection{err: err}
	}
	req.kind = kind
	if req.policy.resumesLaunch {
		stored, request, err := d.storedLaunchRequest(id)
		if err != nil {
			return &spawnRejection{err: err}
		}
		req.worktree = request.Worktree
		if request.ResolvedCwd != "" {
			req.resolvedCwd = request.ResolvedCwd
			req.cwd = request.ResolvedCwd
		}
		req.launch = &spawnLaunch{recorded: true, steps: d.launchSteps(req)}
		req.launch.adopt(stored.Steps)
		if req.worktree != nil && req.worktree.Path != "" && req.launch.stepDone(protocol.LaunchStepKindRepository) {
			req.cwd = req.worktree.Path
		}
		if request.Spawn.Agent != req.msg.Agent || protocol.Deref(request.Spawn.YoloMode) != protocol.Deref(req.msg.YoloMode) {
			return d.recordChangedLaunch(req, request)
		}
		return nil
	}
	req.worktree = d.newLaunchWorktree(req)
	req.launch = &spawnLaunch{steps: d.launchSteps(req)}
	if !d.placesFirst(req) {
		return nil
	}
	if !req.chat() {
		req.terminal = d.launchTerminal(req)
	}
	session := d.spawnSessionRecord(req)
	request, err := d.marshalLaunchRequest(req, launchPolicyOf(req.policy))
	if err == nil {
		err = d.store.AddWithLaunchUnlessTeardown(session, req.chosenLabel(), store.SessionLaunch{Request: request, Steps: req.launch.wire()})
	}
	if err != nil {
		return &spawnRejection{err: fmt.Errorf("persist the launch of session %s: %w", id, err)}
	}
	pausepoint.At(pausepoint.LaunchSessionStored)
	req.launch.recorded = true
	req.placed = d.placeAnnouncing(session, req.placement, req.policy.requester, FactSessionRegistered)
	if req.placed.err != nil {
		d.discardSpawnSession(id)
		return &spawnRejection{err: req.placed.err}
	}
	return nil
}

func (d *Daemon) launchKind(req *spawnRequest) (protocol.SessionKind, error) {
	runs := protocol.SessionKindTerminal
	if !req.isShell && d.factsOrNone(req.agent).Chat {
		runs = protocol.SessionKindChat
	}
	session := d.store.Get(req.msg.ID)
	if session == nil || session.Kind == runs {
		return runs, nil
	}
	return "", fmt.Errorf("session %s is a %s session and %s runs as a %s session; pick a harness that runs as a %s session", req.msg.ID, session.Kind, req.agent, runs, session.Kind)
}

// runLaunch runs the launch from its first step not done. The terminal step ends it: the launch
// row goes in the same step that records the terminal start.
func (d *Daemon) runLaunch(ctx context.Context, req *spawnRequest) (placementOutcome, *spawnRejection) {
	steps := req.launch.steps
	for i := range steps[:len(steps)-1] {
		if steps[i].State == protocol.LaunchStepStateDone {
			continue
		}
		if err := ctx.Err(); err != nil {
			return d.failLaunch(ctx, req, i, err)
		}
		d.markLaunchStep(req, i, protocol.LaunchStepStateRunning, nil)
		err := ctx.Err()
		if err == nil {
			err = steps[i].run(ctx)
		}
		if err != nil {
			return d.failLaunch(ctx, req, i, err)
		}
		d.markLaunchStep(req, i, protocol.LaunchStepStateDone, nil)
	}
	terminal := len(steps) - 1
	if err := ctx.Err(); err != nil {
		return d.failLaunch(ctx, req, terminal, err)
	}
	d.markLaunchStep(req, terminal, protocol.LaunchStepStateRunning, nil)
	if err := ctx.Err(); err != nil {
		return d.failLaunch(ctx, req, terminal, err)
	}
	placed, rejection := d.startLaunchTerminal(ctx, req)
	if rejection != nil {
		return d.failLaunch(ctx, req, terminal, rejection.reason())
	}
	return placed, nil
}

func (d *Daemon) markLaunchStep(req *spawnRequest, index int, state protocol.LaunchStepState, failure error) {
	step := &req.launch.steps[index].LaunchStep
	now := time.Now().UTC().Format(time.RFC3339Nano)
	step.State, step.Error = state, nil
	switch state {
	case protocol.LaunchStepStateRunning:
		step.StartedAt, step.FinishedAt = protocol.Ptr(now), nil
	case protocol.LaunchStepStateDone, protocol.LaunchStepStateFailed:
		step.FinishedAt = protocol.Ptr(now)
	}
	if failure != nil {
		step.Error = protocol.Ptr(failure.Error())
	}
	if req.launch.recorded {
		if err := d.store.SetLaunchStep(req.msg.ID, index, *step, busFact(FactSessionLaunchChanged, string(req.msg.ID))); err != nil {
			d.logf("launch %s: record step %s: %v", req.msg.ID, step.Kind, err)
		} else {
			d.announceCommitted()
		}
	}
	if state == protocol.LaunchStepStateRunning {
		pausepoint.At(pausepoint.LaunchStepRunning)
		crashpoint.At(crashLaunchStepRunning)
	}
}

const crashLaunchStepRunning = "launch-step-running-crash"

// failLaunch keeps a failed user-started launch on its session, with its turn open, until
// retry_launch or a close; any other recorded launch goes with its session, as an unplaced
// start fails today. A launch its close cancelled is the close's to remove.
func (d *Daemon) failLaunch(ctx context.Context, req *spawnRequest, index int, failure error) (placementOutcome, *spawnRejection) {
	id := req.msg.ID
	rejection := &spawnRejection{err: failure}
	if !req.launch.recorded {
		d.removeDroppedLaunchWorktree(id, req.worktree, protocol.Deref(req.msg.Host))
		return placementOutcome{}, rejection
	}
	if d.launchRuns.closing(id) {
		return placementOutcome{}, rejection
	}
	d.markLaunchStep(req, index, protocol.LaunchStepStateFailed, failure)
	d.keepOrDropFailedLaunch(id, req.policy.userStarted)
	if req.policy.userStarted {
		return req.placed, rejection
	}
	return placementOutcome{}, rejection
}

// failLaunchBeforeItsSteps records on its first step not done the refusal of a retried or resumed
// launch that the pipeline turned down before any step ran.
func (d *Daemon) failLaunchBeforeItsSteps(id protocol.SessionID, userStarted bool, failure error) {
	release := d.acquireSpawnLock(id)
	defer release()
	stored, ok := d.store.SessionLaunch(id)
	if !ok {
		return
	}
	index := slices.IndexFunc(stored.Steps, func(s protocol.LaunchStep) bool { return s.State != protocol.LaunchStepStateDone })
	if index < 0 {
		return
	}
	step := stored.Steps[index]
	step.State, step.Error, step.FinishedAt = protocol.LaunchStepStateFailed, protocol.Ptr(failure.Error()), protocol.Ptr(time.Now().UTC().Format(time.RFC3339Nano))
	if err := d.store.SetLaunchStep(id, index, step, busFact(FactSessionLaunchChanged, string(id))); err != nil {
		d.logf("launch %s: record step %s: %v", id, step.Kind, err)
	} else {
		d.announceCommitted()
	}
	d.keepOrDropFailedLaunch(id, userStarted)
}

func (d *Daemon) keepOrDropFailedLaunch(id protocol.SessionID, userStarted bool) {
	if userStarted {
		d.openFailedLaunchTurn(id)
		return
	}
	d.dropLaunchSession(id)
}

// The session's monitor holds its turn when one watches it on this machine. A session bound for
// an outpost has none until its terminal starts there, so the store holds its failed launch's turn.
func (d *Daemon) openFailedLaunchTurn(id protocol.SessionID) {
	now := time.Now()
	if monitor := d.sessionMonitor(id); monitor != nil {
		monitor.OpenFailedLaunchTurn(now)
		return
	}
	if stamps := d.store.TurnStamps(id); !stamps.OpenedAt.After(stamps.SettledAt) && d.store.SetTurn(id, now, stamps.SettledAt) {
		d.publishFact(FactSessionStateChanged, string(id), nil)
	}
}

func (d *Daemon) settleFailedLaunchTurn(id protocol.SessionID) {
	now := time.Now()
	if monitor := d.sessionMonitor(id); monitor != nil {
		monitor.SettleFailedLaunchTurn(now)
		return
	}
	if stamps := d.store.TurnStamps(id); stamps.OpenedAt.After(stamps.SettledAt) && d.store.SetTurn(id, stamps.OpenedAt, now) {
		d.publishFact(FactSessionStateChanged, string(id), nil)
	}
}

func (d *Daemon) endLaunch(id protocol.SessionID, facts ...store.BusEvent) bool {
	if !d.hasLaunch(id) {
		return false
	}
	removed, err := d.store.RemoveSessionLaunch(id, facts...)
	if err != nil {
		d.logf("launch %s: remove the finished launch: %v", id, err)
		return false
	}
	return removed
}

// dropLaunchSession removes a session whose launch never started its terminal, with the worktree
// its launch made. It was never a running session, so it leaves no ledger row.
func (d *Daemon) dropLaunchSession(id protocol.SessionID) {
	unregistered := d.sessionForBroadcast(d.store.Get(id))
	_, request, _ := d.storedLaunchRequest(id)
	func() {
		defer d.announceUnplacement(id)()
		d.discardSpawnSession(id)
	}()
	d.removeDroppedLaunchWorktree(id, request.Worktree, protocol.Deref(request.Spawn.Host))
	if unregistered != nil {
		d.publishFact(FactSessionUnregistered, string(id), unregistered)
	}
}

// closeUnfinishedLaunch closes a session whose launch has not started its terminal: it cancels the
// running step, waits for it to stop, then drops the session. It reports false when the session
// has no launch, or its launch finished meanwhile, so the regular close applies.
func (d *Daemon) closeUnfinishedLaunch(id protocol.SessionID) bool {
	if _, ok := d.store.SessionLaunch(id); !ok {
		return false
	}
	for {
		d.launchRuns.cancelAndWait(id)
		release := d.acquireSpawnLock(id)
		if d.launchRuns.active(id) {
			release()
			continue
		}
		defer release()
		if _, ok := d.store.SessionLaunch(id); !ok {
			return false
		}
		d.dropLaunchSession(id)
		return true
	}
}

func (d *Daemon) hasLaunch(id protocol.SessionID) bool {
	_, ok := d.store.SessionLaunch(id)
	return ok
}

// resumeLaunches runs again every launch the previous daemon left unfinished, from its first
// step not done. A failed launch waits for retry_launch or a close instead, and a pending
// delegation's launch is resumed by its operation, which tends the seed first.
func (d *Daemon) resumeLaunches() {
	delegated := map[protocol.SessionID]bool{}
	if pending, err := d.store.PendingDelegationOperations(); err == nil {
		for _, record := range pending {
			delegated[record.Operation.SessionID] = true
		}
	} else {
		d.logf("resume launches: list pending delegations: %v", err)
	}
	for _, id := range d.store.UnfinishedLaunches() {
		if delegated[id] {
			continue
		}
		stored, request, err := d.storedLaunchRequest(id)
		if err != nil {
			d.logf("resume launch: %v", err)
			continue
		}
		if _, failed := failedStep(stored.Steps); failed {
			continue
		}
		d.life.Go("resumeLaunch", func() {
			ctx, end, ok := d.launchRuns.tryBegin(d.life.Context(), id)
			if !ok {
				return
			}
			defer end()
			msg, policy := request.resumed()
			policy.launchCtx = ctx
			if _, rejection := d.runSpawnPipelineReporting(msg, policy); rejection != nil {
				d.logf("resume the launch of session %s: %v", id, rejection.reason())
			}
		})
	}
}

func (d *Daemon) handleRetryLaunchWS(client *wsClient, msg *protocol.RetryLaunchMessage) {
	answer := func(err error) {
		result := &protocol.RetryLaunchResultMessage{Event: protocol.EventRetryLaunchResult, RequestID: msg.RequestID, Success: err == nil}
		if err != nil {
			result.Error = protocol.Ptr(err.Error())
		}
		d.sendToClient(client, result)
	}
	d.life.Go("retryLaunch", func() { answer(d.retryLaunch(msg.SessionID, msg.Choices)) })
}

// retryLaunch runs a failed launch again from its failed step, with other choices when given. It
// answers when that run ends.
func (d *Daemon) retryLaunch(id protocol.SessionID, choices *protocol.LaunchChoices) error {
	if err := d.failedLaunch(id); err != nil {
		return err
	}
	ctx, end, ok := d.launchRuns.tryBegin(d.life.Context(), id)
	if !ok {
		return fmt.Errorf("the launch of session %s has not failed", id)
	}
	defer end()
	msg, policy, err := d.prepareRetryLaunch(ctx, id, choices)
	if err != nil {
		return err
	}
	policy.launchCtx = ctx
	_, rejection := d.runSpawnPipelineReporting(msg, policy)
	return rejection.reason()
}

func (d *Daemon) prepareRetryLaunch(ctx context.Context, id protocol.SessionID, choices *protocol.LaunchChoices) (*protocol.SpawnSessionMessage, internalSpawnPolicy, error) {
	release := d.acquireSpawnLock(id)
	defer release()
	if err := ctx.Err(); err != nil {
		return nil, internalSpawnPolicy{}, err
	}
	if err := d.failedLaunch(id); err != nil {
		return nil, internalSpawnPolicy{}, err
	}
	_, request, err := d.storedLaunchRequest(id)
	if err != nil {
		return nil, internalSpawnPolicy{}, err
	}
	d.settleFailedLaunchTurn(id)
	msg, policy := request.resumed()
	if choices != nil {
		if choices.Agent != msg.Agent {
			msg.Agent, msg.Model, msg.Effort, msg.Executable = choices.Agent, nil, nil, nil
		}
		msg.YoloMode = choices.YoloMode
	}
	return msg, policy, nil
}

// recordChangedLaunch saves a launch that runs again with other choices than it started with: its
// session as the new harness has it, and its steps as they now run, so a later retry or restart
// goes on with them.
func (d *Daemon) recordChangedLaunch(req *spawnRequest, was launchRequest) *spawnRejection {
	request, err := d.marshalLaunchRequest(req, was.Policy)
	if err == nil && was.Spawn.Agent != req.msg.Agent {
		err = d.store.SetSessionLifetime(req.msg.ID, harness.InTerminal)
	}
	if err == nil {
		err = d.store.AddWithLaunchUnlessTeardown(d.spawnSessionRecord(req), req.chosenLabel(), store.SessionLaunch{Request: request, Steps: req.launch.wire()}, busFact(FactSessionLaunchChanged, string(req.msg.ID)))
	}
	if err != nil {
		return &spawnRejection{err: fmt.Errorf("record the changed launch of session %s: %w", req.msg.ID, err)}
	}
	d.announceCommitted()
	return nil
}

func (d *Daemon) failedLaunch(id protocol.SessionID) error {
	stored, ok := d.store.SessionLaunch(id)
	if !ok {
		return fmt.Errorf("session %s has no launch", id)
	}
	if _, failed := failedStep(stored.Steps); !failed {
		return fmt.Errorf("the launch of session %s has not failed", id)
	}
	return nil
}

// launchRuns holds the running launch of each session, so a close can cancel it and wait.
type launchRuns struct {
	mu   sync.Mutex
	runs map[protocol.SessionID]*launchRun
}

type launchRun struct {
	cancel  context.CancelFunc
	done    chan struct{}
	closing bool
}

func (r *launchRuns) begin(parent context.Context, id protocol.SessionID) (context.Context, func()) {
	ctx, cancel := context.WithCancel(parent)
	run := &launchRun{cancel: cancel, done: make(chan struct{})}
	r.mu.Lock()
	if r.runs == nil {
		r.runs = map[protocol.SessionID]*launchRun{}
	}
	r.runs[id] = run
	r.mu.Unlock()
	return ctx, r.ender(id, run)
}

func (r *launchRuns) tryBegin(parent context.Context, id protocol.SessionID) (context.Context, func(), bool) {
	r.mu.Lock()
	if r.runs != nil && r.runs[id] != nil {
		r.mu.Unlock()
		return nil, nil, false
	}
	ctx, cancel := context.WithCancel(parent)
	run := &launchRun{cancel: cancel, done: make(chan struct{})}
	if r.runs == nil {
		r.runs = map[protocol.SessionID]*launchRun{}
	}
	r.runs[id] = run
	r.mu.Unlock()
	return ctx, r.ender(id, run), true
}

func (r *launchRuns) ender(id protocol.SessionID, run *launchRun) func() {
	return func() {
		r.mu.Lock()
		if r.runs[id] == run {
			delete(r.runs, id)
		}
		r.mu.Unlock()
		run.cancel()
		close(run.done)
	}
}

func (r *launchRuns) active(id protocol.SessionID) bool {
	r.mu.Lock()
	defer r.mu.Unlock()
	return r.runs != nil && r.runs[id] != nil
}

func (r *launchRuns) cancelAndWait(id protocol.SessionID) {
	r.mu.Lock()
	run := r.runs[id]
	if run != nil {
		run.closing = true
	}
	r.mu.Unlock()
	if run == nil {
		return
	}
	run.cancel()
	pausepoint.At(pausepoint.LaunchCloseWaiting)
	<-run.done
}

func (r *launchRuns) closing(id protocol.SessionID) bool {
	r.mu.Lock()
	defer r.mu.Unlock()
	run := r.runs[id]
	return run != nil && run.closing
}
